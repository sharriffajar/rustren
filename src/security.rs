use anyhow::{Result, anyhow, bail};
use std::io;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::time::Duration;

use crate::schema::{Layer, LayerKind, Scene};

/// Custom `ureq::Resolver` that validates every resolved IP address at connect
/// time against `is_blocked_ip`, eliminating DNS-rebinding TOCTOU windows
/// between URL pre-validation and socket connection.
#[derive(Debug, Default)]
struct SafeDnsResolver;

impl ureq::Resolver for SafeDnsResolver {
    fn resolve(&self, netloc: &str) -> io::Result<Vec<SocketAddr>> {
        let host = extract_netloc_host(netloc);
        if is_blocked_hostname(host) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("Blocked SSRF target host: {host}"),
            ));
        }
        let addrs: Vec<SocketAddr> = netloc.to_socket_addrs()?.collect();
        if addrs.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::AddrNotAvailable,
                format!("Host '{netloc}' resolved to no addresses"),
            ));
        }
        for addr in &addrs {
            if is_blocked_ip(addr.ip()) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("Blocked SSRF resolved IP {} for '{netloc}'", addr.ip()),
                ));
            }
        }
        Ok(addrs)
    }
}

fn extract_netloc_host(netloc: &str) -> &str {
    if let Some(rest) = netloc.strip_prefix('[')
        && let Some(end) = rest.find(']')
    {
        return &rest[..end];
    }
    netloc.rsplit_once(':').map(|(h, _)| h).unwrap_or(netloc)
}

fn is_blocked_hostname(host: &str) -> bool {
    let trimmed = host.trim_end_matches('.');
    trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("localhost")
        || trimmed
            .rsplit_once('.')
            .is_some_and(|(_, tld)| tld.eq_ignore_ascii_case("localhost"))
}

/// Build an outbound HTTP agent with redirects disabled and connect-time IP
/// validation via [`SafeDnsResolver`] (preventing DNS rebinding and redirect
/// bypasses across asset downloads, webhooks, and proxies).
pub fn build_safe_http_agent(connect_timeout: Duration, total_timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(connect_timeout)
        .timeout(total_timeout)
        .redirects(0)
        .resolver(SafeDnsResolver)
        .build()
}

/// Validates that a remote URL uses http/https and does not resolve to private, loopback,
/// link-local, or otherwise non-routable IP addresses (SSRF protection).
pub fn validate_remote_url(raw_url: &str) -> Result<()> {
    let trimmed = raw_url.trim();
    if trimmed
        .bytes()
        .any(|b| b <= 0x20 || b == 0x7f || b == b'\\')
    {
        bail!("Invalid characters in URL: {raw_url}");
    }
    let (is_https, rest) = if trimmed.len() >= 8 && trimmed[..8].eq_ignore_ascii_case("https://") {
        (true, &trimmed[8..])
    } else if trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("http://") {
        (false, &trimmed[7..])
    } else {
        bail!("Only http:// and https:// URLs are allowed: {raw_url}");
    };
    let default_port = if is_https { 443 } else { 80 };

    // Match WHATWG URL authority termination (`/`, `\`, `?`, `#`) used by `ureq`/`url`.
    let authority = rest.split(['/', '\\', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or("");
    if host_port.is_empty() {
        bail!("Missing host in URL: {raw_url}");
    }

    let (host, port) = if host_port.starts_with('[') {
        let end = host_port
            .find(']')
            .ok_or_else(|| anyhow!("Invalid IPv6 host in URL: {raw_url}"))?;
        let h = &host_port[1..end];
        let after = &host_port[end + 1..];
        let p = if after.is_empty() {
            default_port
        } else if let Some(p_str) = after.strip_prefix(':') {
            p_str
                .parse::<u16>()
                .ok()
                .filter(|&p| p > 0)
                .ok_or_else(|| anyhow!("Invalid port in URL: {raw_url}"))?
        } else {
            bail!("Invalid authority in URL: {raw_url}");
        };
        (h, p)
    } else if let Some((h, p_str)) = host_port.rsplit_once(':') {
        let p = p_str
            .parse::<u16>()
            .ok()
            .filter(|&p| p > 0)
            .ok_or_else(|| anyhow!("Invalid port in URL: {raw_url}"))?;
        (h, p)
    } else {
        (host_port, default_port)
    };

    if is_blocked_hostname(host) {
        bail!("Blocked SSRF target host: {host}");
    }

    if let Ok(ip) = host.parse::<IpAddr>() {
        if is_blocked_ip(ip) {
            bail!("Blocked SSRF target IP: {ip}");
        }
        return Ok(());
    }

    let addrs = (host, port)
        .to_socket_addrs()
        .map_err(|e| anyhow!("Failed to resolve host '{host}': {e}"))?;

    let mut resolved_any = false;
    for addr in addrs {
        resolved_any = true;
        if is_blocked_ip(addr.ip()) {
            bail!("Blocked SSRF resolved IP {} for host '{host}'", addr.ip());
        }
    }
    if !resolved_any {
        bail!("Host '{host}' resolved to no addresses");
    }
    Ok(())
}

fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.is_unspecified()
                || a == 0 // 0.0.0.0/8 "this network"
                || (a == 100 && (b & 0b1100_0000) == 64) // CGNAT 100.64.0.0/10
                || (a == 192 && b == 0 && c == 0) // IETF protocol assignments 192.0.0.0/24
                || (a == 192 && b == 0 && c == 2) // TEST-NET-1 192.0.2.0/24
                || (a == 198 && (b == 18 || b == 19)) // Benchmark 198.18.0.0/15
                || (a == 198 && b == 51 && c == 100) // TEST-NET-2 198.51.100.0/24
                || (a == 203 && b == 0 && c == 113) // TEST-NET-3 203.0.113.0/24
                || a >= 240 // Reserved / Class E 240.0.0.0/4
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_blocked_ip(IpAddr::V4(v4));
            }
            let segs = v6.segments();
            // Deprecated IPv4-compatible `::w.x.y.z` (e.g. `::127.0.0.1`)
            if segs[0..6] == [0, 0, 0, 0, 0, 0] && (segs[6] != 0 || segs[7] > 1) {
                let v4 = std::net::Ipv4Addr::new(
                    (segs[6] >> 8) as u8,
                    (segs[6] & 0xff) as u8,
                    (segs[7] >> 8) as u8,
                    (segs[7] & 0xff) as u8,
                );
                return is_blocked_ip(IpAddr::V4(v4));
            }
            // NAT64 well-known prefix `64:ff9b::/96`
            if segs[0] == 0x0064 && segs[1] == 0xff9b && segs[2..6] == [0, 0, 0, 0] {
                let v4 = std::net::Ipv4Addr::new(
                    (segs[6] >> 8) as u8,
                    (segs[6] & 0xff) as u8,
                    (segs[7] >> 8) as u8,
                    (segs[7] & 0xff) as u8,
                );
                return is_blocked_ip(IpAddr::V4(v4));
            }
            // 6to4 `2002::/16`
            if segs[0] == 0x2002 {
                let v4 = std::net::Ipv4Addr::new(
                    (segs[1] >> 8) as u8,
                    (segs[1] & 0xff) as u8,
                    (segs[2] >> 8) as u8,
                    (segs[2] & 0xff) as u8,
                );
                return is_blocked_ip(IpAddr::V4(v4));
            }
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (segs[0] == 0x2001 && segs[1] == 0x0000) // Teredo 2001::/32
                || (segs[0] == 0x2001 && segs[1] == 0x0db8) // Documentation 2001:db8::/32
                || ((segs[0] & 0xfe00) == 0xfc00) // Unique local fc00::/7
                || ((segs[0] & 0xffc0) == 0xfe80) // Link-local fe80::/10
        }
    }
}

#[cfg_attr(not(feature = "server"), allow(dead_code))]
#[derive(Clone)]
pub struct ServiceLimits {
    pub allow_local_paths: bool,
    pub max_width: u32,
    pub max_height: u32,
    pub max_pixels: u64,
    pub max_fps: u32,
    pub max_duration_secs: f32,
}

impl Default for ServiceLimits {
    fn default() -> Self {
        Self {
            allow_local_paths: false,
            max_width: 1920,
            max_height: 1920,
            max_pixels: 1080 * 1920,
            max_fps: 60,
            max_duration_secs: 60.0,
        }
    }
}

/// Validates scene limits and asset sources for untrusted API submissions.
#[cfg_attr(not(feature = "server"), allow(dead_code))]
pub fn validate_scene_for_service(scene: &Scene, limits: &ServiceLimits) -> Result<()> {
    const MAX_FONTS: usize = 32;
    const MAX_AUDIO_TRACKS: usize = 32;

    if scene.canvas.width == 0 || scene.canvas.height == 0 {
        bail!("Canvas dimensions must be > 0");
    }
    if scene.canvas.width > limits.max_width || scene.canvas.height > limits.max_height {
        bail!(
            "Canvas dimensions {}x{} exceed maximum allowed {}x{}",
            scene.canvas.width,
            scene.canvas.height,
            limits.max_width,
            limits.max_height
        );
    }
    let pixels = scene.canvas.width as u64 * scene.canvas.height as u64;
    if pixels > limits.max_pixels {
        bail!(
            "Canvas pixel count ({}) exceeds maximum allowed ({})",
            pixels,
            limits.max_pixels
        );
    }
    if scene.canvas.fps == 0 || scene.canvas.fps > limits.max_fps {
        bail!("Canvas fps must be between 1 and {}", limits.max_fps);
    }
    if !scene.canvas.duration_secs.is_finite() || scene.canvas.duration_secs <= 0.0 {
        bail!(
            "Canvas duration_secs ({:.2}s) must be finite and > 0",
            scene.canvas.duration_secs
        );
    }
    if limits.max_duration_secs > 0.0 && scene.canvas.duration_secs > limits.max_duration_secs {
        bail!(
            "Canvas duration_secs ({:.2}s) exceeds server/VPS limit ({:.2}s); pass `--max-duration-secs 0` on a private worker or run `rustren render` locally for longer videos",
            scene.canvas.duration_secs,
            limits.max_duration_secs
        );
    }
    if scene.fonts.len() > MAX_FONTS {
        bail!(
            "Font list ({}) exceeds maximum allowed ({MAX_FONTS})",
            scene.fonts.len()
        );
    }
    if scene.audio.len() > MAX_AUDIO_TRACKS {
        bail!(
            "Audio track count ({}) exceeds maximum allowed ({MAX_AUDIO_TRACKS})",
            scene.audio.len()
        );
    }

    for font in &scene.fonts {
        validate_asset_ref(font, limits.allow_local_paths, false)?;
    }
    for audio in &scene.audio {
        validate_asset_ref(&audio.src, limits.allow_local_paths, false)?;
    }
    let mut layer_count: usize = 0;
    validate_layers_assets(&scene.layers, limits.allow_local_paths, 0, &mut layer_count)?;
    Ok(())
}

#[cfg_attr(not(feature = "server"), allow(dead_code))]
fn validate_layers_assets(
    layers: &[Layer],
    allow_local_paths: bool,
    depth: usize,
    layer_count: &mut usize,
) -> Result<()> {
    const MAX_DEPTH: usize = 16;
    const MAX_LAYERS: usize = 512;
    const MAX_ANIMATIONS_PER_LAYER: usize = 256;
    const MAX_KEYFRAMES_PER_ANIM: usize = 256;
    const MAX_INLINE_SVG_BYTES: usize = 2 * 1024 * 1024;

    if depth > MAX_DEPTH {
        bail!("Layer nesting depth exceeds maximum allowed ({MAX_DEPTH})");
    }
    for layer in layers {
        *layer_count += 1;
        if *layer_count > MAX_LAYERS {
            bail!("Total layer count exceeds maximum allowed ({MAX_LAYERS})");
        }
        if !layer.blur.is_finite() || layer.blur < 0.0 || layer.blur > 200.0 {
            bail!(
                "Layer blur ({}) must be finite and within 0.0..=200.0",
                layer.blur
            );
        }
        if let Some(ref s) = layer.shadow {
            if !s.blur.is_finite() || s.blur < 0.0 || s.blur > 200.0 {
                bail!(
                    "Layer shadow.blur ({}) must be finite and within 0.0..=200.0",
                    s.blur
                );
            }
            if !s.offset_x.is_finite()
                || !s.offset_y.is_finite()
                || s.offset_x.abs() > 2000.0
                || s.offset_y.abs() > 2000.0
            {
                bail!("Layer shadow offset must be finite and within -2000.0..=2000.0");
            }
        }
        if layer.animations.len() > MAX_ANIMATIONS_PER_LAYER {
            bail!(
                "Layer animations ({}) exceed maximum allowed ({MAX_ANIMATIONS_PER_LAYER})",
                layer.animations.len()
            );
        }
        for anim in &layer.animations {
            if anim.keyframes.len() > MAX_KEYFRAMES_PER_ANIM {
                bail!(
                    "Animation keyframes ({}) exceed maximum allowed ({MAX_KEYFRAMES_PER_ANIM})",
                    anim.keyframes.len()
                );
            }
        }
        if let Some(ref w) = layer.wave_warp
            && (!w.amplitude.is_finite() || w.amplitude.abs() > 500.0)
        {
            bail!(
                "wave_warp.amplitude ({}) exceeds maximum allowed (500.0)",
                w.amplitude
            );
        }
        if let Some(ref e) = layer.echo
            && e.count > 24
        {
            bail!("echo.count ({}) exceeds maximum allowed (24)", e.count);
        }
        if let Some(ref matte) = layer.matte_layer {
            validate_layers_assets(
                std::slice::from_ref(matte.as_ref()),
                allow_local_paths,
                depth + 1,
                layer_count,
            )?;
        }
        for extra_src in [
            layer.uv_warp.as_ref().and_then(|u| u.mask_src.as_deref()),
            layer.relight.as_ref().and_then(|r| r.normal_src.as_deref()),
            layer
                .relight
                .as_ref()
                .and_then(|r| r.emission_src.as_deref()),
        ]
        .into_iter()
        .flatten()
        {
            validate_asset_ref(extra_src, allow_local_paths, false)?;
        }
        match &layer.kind {
            LayerKind::Image { src, .. }
            | LayerKind::Video { src, .. }
            | LayerKind::Lottie { src, .. } => {
                validate_asset_ref(src, allow_local_paths, false)?;
            }
            LayerKind::Scene3d { src, .. } => {
                if !src.trim().is_empty() {
                    validate_asset_ref(src, allow_local_paths, false)?;
                }
            }
            LayerKind::Caption { src: Some(src), .. } => {
                validate_asset_ref(src, allow_local_paths, false)?;
            }
            LayerKind::Text {
                outline, dynamic, ..
            } => {
                if let Some(ol) = outline
                    && (!ol.width.is_finite() || ol.width < 0.0 || ol.width > 64.0)
                {
                    bail!(
                        "Text outline.width ({}) must be within 0.0..=64.0",
                        ol.width
                    );
                }
                if let Some(crate::schema::DynamicTextSpec::Counter { decimals, .. }) = dynamic
                    && *decimals > 12
                {
                    bail!("Dynamic counter decimals ({decimals}) exceeds maximum allowed (12)");
                }
            }
            LayerKind::Svg { src, .. } => {
                if src.trim().starts_with("<svg") && src.len() > MAX_INLINE_SVG_BYTES {
                    bail!(
                        "Inline SVG size ({} bytes) exceeds maximum allowed ({MAX_INLINE_SVG_BYTES})",
                        src.len()
                    );
                }
                validate_asset_ref(src, allow_local_paths, true)?;
            }
            LayerKind::Vector2d { src, script, .. } => {
                if !src.trim().is_empty() {
                    validate_asset_ref(src, allow_local_paths, false)?;
                }
                if !script.trim().is_empty() && script.len() > MAX_INLINE_SVG_BYTES * 16 {
                    bail!("Inline vector2d script size exceeds maximum allowed");
                }
            }
            LayerKind::Web { src, .. } => {
                if !src.trim().is_empty() {
                    validate_asset_ref(src, allow_local_paths, false)?;
                }
            }
            LayerKind::Container { children, .. } => {
                validate_layers_assets(children, allow_local_paths, depth + 1, layer_count)?;
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg_attr(not(feature = "server"), allow(dead_code))]
fn validate_asset_ref(src: &str, allow_local_paths: bool, allow_inline_svg: bool) -> Result<()> {
    let trimmed = src.trim();
    if allow_inline_svg && trimmed.starts_with("<svg") {
        return Ok(());
    }
    if (trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("http://"))
        || (trimmed.len() >= 8 && trimmed[..8].eq_ignore_ascii_case("https://"))
    {
        return validate_remote_url(trimmed);
    }
    if !allow_local_paths {
        bail!("Local file paths are disabled in service mode: {src}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ureq::Resolver;

    #[test]
    fn test_ssrf_blocks_private_loopback_reserved_and_malformed() {
        for bad in [
            "http://127.0.0.1:8080/secret",
            "http://localhost/admin",
            "http://localhost./admin",
            "http://api.localhost/admin",
            "http://169.254.169.254/latest/meta-data/",
            "http://192.168.1.10/img.png",
            "http://10.0.0.1/audio.mp3",
            "http://100.64.0.1/internal",
            "http://198.18.0.1/bench",
            "http://240.0.0.1/reserved",
            "http://[::1]/test",
            "http://[::ffff:127.0.0.1]/test",
            "http://[64:ff9b::127.0.0.1]/test",
            "http://93.184.216.34:notaport/test",
            "http://93.184.216.34:0/test",
            "file:///etc/passwd",
        ] {
            assert!(
                validate_remote_url(bad).is_err(),
                "expected URL to be rejected: {bad}"
            );
        }
    }

    #[test]
    fn test_ssrf_allows_public_ip() {
        assert!(validate_remote_url("https://93.184.216.34/image.png").is_ok());
        assert!(validate_remote_url("HTTPS://93.184.216.34:443/image.png").is_ok());
    }

    #[test]
    fn test_safe_dns_resolver_blocks_private_at_connect_time() {
        let resolver = SafeDnsResolver;
        assert!(resolver.resolve("127.0.0.1:80").is_err());
        assert!(resolver.resolve("localhost:8080").is_err());
        assert!(resolver.resolve("sub.localhost.:443").is_err());
        assert!(resolver.resolve("[::1]:80").is_err());
        assert!(resolver.resolve("169.254.169.254:80").is_err());
        let ok = resolver.resolve("93.184.216.34:443").unwrap();
        assert_eq!(ok.len(), 1);
    }

    #[test]
    fn test_service_limits_reject_dos_shadow_blur_particles_and_negative_blur() {
        let limits = ServiceLimits::default();
        let bad_shadow: Scene = serde_json::from_str(
            r##"{"canvas":{"width":320,"height":180,"fps":30,"duration_secs":1.0},"layers":[{"type":"rect","x":0,"y":0,"width":10,"height":10,"color":"#FFFFFF","shadow":{"blur":999.0}}]}"##,
        )
        .unwrap();
        assert!(validate_scene_for_service(&bad_shadow, &limits).is_err());

        let neg_blur: Scene = serde_json::from_str(
            r##"{"canvas":{"width":320,"height":180,"fps":30,"duration_secs":1.0},"layers":[{"type":"rect","x":0,"y":0,"width":10,"height":10,"color":"#FFFFFF","blur":-5.0}]}"##,
        )
        .unwrap();
        assert!(validate_scene_for_service(&neg_blur, &limits).is_err());
    }

    #[test]
    fn test_service_limits_zero_max_duration_means_unlimited() {
        let long_scene: Scene = serde_json::from_str(
            r##"{"canvas":{"width":1920,"height":1080,"fps":30,"duration_secs":600.0},"layers":[{"type":"rect","x":0,"y":0,"width":10,"height":10,"color":"#FFFFFF"}]}"##,
        )
        .unwrap();
        // Default 60s VPS limit still rejects 600s scene
        assert!(validate_scene_for_service(&long_scene, &ServiceLimits::default()).is_err());
        // Private worker `--max-duration-secs 0` allows arbitrary positive finite durations
        let unlimited = ServiceLimits {
            max_duration_secs: 0.0,
            ..ServiceLimits::default()
        };
        assert!(validate_scene_for_service(&long_scene, &unlimited).is_ok());
    }

    #[test]
    fn test_showreel_example_passes_remote_bundle_worker_limits() {
        let json = std::fs::read_to_string("examples/showreel.json")
            .expect("examples/showreel.json should exist");
        let scene: Scene = serde_json::from_str(&json).expect("showreel.json should parse");
        let limits = ServiceLimits {
            allow_local_paths: true,
            max_duration_secs: 0.0,
            ..ServiceLimits::default()
        };
        validate_scene_for_service(&scene, &limits)
            .expect("examples/showreel.json should pass remote bundle worker validation");
    }
}
