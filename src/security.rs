use anyhow::{Result, anyhow, bail};
use std::net::{IpAddr, ToSocketAddrs};

use crate::schema::{Layer, LayerKind, Scene};

/// Validates that a remote URL uses http/https and does not resolve to private, loopback,
/// link-local, or otherwise non-routable IP addresses (SSRF protection).
pub fn validate_remote_url(raw_url: &str) -> Result<()> {
    let trimmed = raw_url.trim();
    if trimmed.bytes().any(|b| b <= 0x20 || b == 0x7f || b == b'\\') {
        bail!("Invalid characters in URL: {raw_url}");
    }
    let rest = if let Some(r) = trimmed.strip_prefix("https://") {
        r
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        r
    } else {
        bail!("Only http:// and https:// URLs are allowed: {raw_url}");
    };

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
        let p = host_port[end + 1..]
            .strip_prefix(':')
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(if trimmed.starts_with("https://") {
                443
            } else {
                80
            });
        (h, p)
    } else if let Some((h, p_str)) = host_port.rsplit_once(':') {
        let p = p_str.parse::<u16>().unwrap_or(80);
        (h, p)
    } else {
        (
            host_port,
            if trimmed.starts_with("https://") {
                443
            } else {
                80
            },
        )
    };

    if host.eq_ignore_ascii_case("localhost") {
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
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.is_unspecified()
                || v4.octets()[0] == 0
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 64) // CGNAT 100.64.0.0/10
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
    if scene.canvas.duration_secs > limits.max_duration_secs {
        bail!(
            "Canvas duration_secs ({:.2}s) exceeds server/VPS limit ({:.2}s); run `rustren render` locally for longer videos",
            scene.canvas.duration_secs,
            limits.max_duration_secs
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
    if depth > MAX_DEPTH {
        bail!("Layer nesting depth exceeds maximum allowed ({MAX_DEPTH})");
    }
    for layer in layers {
        *layer_count += 1;
        if *layer_count > MAX_LAYERS {
            bail!("Total layer count exceeds maximum allowed ({MAX_LAYERS})");
        }
        if layer.blur > 200.0 || !layer.blur.is_finite() {
            bail!(
                "Layer blur ({}) exceeds maximum allowed (200.0)",
                layer.blur
            );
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
            LayerKind::Three { src, .. } => {
                if !allow_local_paths {
                    bail!("Three.js <three> layers are disabled in service mode: {src}");
                }
            }
            LayerKind::Waveform {
                audio_src: Some(src),
                ..
            }
            | LayerKind::Caption { src: Some(src), .. } => {
                validate_asset_ref(src, allow_local_paths, false)?;
            }
            #[cfg(feature = "exp-3d")]
            LayerKind::Mesh3d { src, texture, .. } => {
                if let Some(s) = src {
                    validate_asset_ref(s, allow_local_paths, false)?;
                }
                if let Some(t) = texture {
                    validate_asset_ref(t, allow_local_paths, false)?;
                }
            }
            LayerKind::Text {
                outline, dynamic, ..
            } => {
                if let Some(ol) = outline
                    && (!ol.width.is_finite() || ol.width < 0.0 || ol.width > 64.0)
                {
                    bail!("Text outline.width ({}) must be within 0.0..=64.0", ol.width);
                }
                if let Some(crate::schema::DynamicTextSpec::Counter { decimals, .. }) = dynamic
                    && *decimals > 12
                {
                    bail!("Dynamic counter decimals ({decimals}) exceeds maximum allowed (12)");
                }
            }
            LayerKind::Svg { src, .. } => validate_asset_ref(src, allow_local_paths, true)?,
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
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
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

    #[test]
    fn test_ssrf_blocks_private_and_loopback() {
        assert!(validate_remote_url("http://127.0.0.1:8080/secret").is_err());
        assert!(validate_remote_url("http://localhost/admin").is_err());
        assert!(validate_remote_url("http://169.254.169.254/latest/meta-data/").is_err());
        assert!(validate_remote_url("http://192.168.1.10/img.png").is_err());
        assert!(validate_remote_url("http://10.0.0.1/audio.mp3").is_err());
        assert!(validate_remote_url("http://[::1]/test").is_err());
        assert!(validate_remote_url("file:///etc/passwd").is_err());
    }

    #[test]
    fn test_ssrf_allows_public_ip() {
        assert!(validate_remote_url("https://93.184.216.34/image.png").is_ok());
    }
}
