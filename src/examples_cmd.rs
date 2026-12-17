//! Curated, self-contained scenes for `rustren examples`.
//!
//! Agents do worse when they have to guess a working scene shape from prose,
//! so this command keeps a handful of minimal, copy-ready snippets embedded in
//! the binary. Every snippet is compiled and validated by a conformance test,
//! so they cannot drift away from the real schema.

/// One copy-ready scene example.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Example {
    /// Stable identifier used by `rustren examples <name>`.
    pub name: &'static str,
    /// One-line description of what the snippet shows.
    pub description: &'static str,
    /// `html` or `json`.
    pub format: &'static str,
    /// Search tags, e.g. `["text", "animation"]`.
    pub tags: &'static [&'static str],
    /// The full scene source, ready to save to a file.
    pub source: &'static str,
}

pub const EXAMPLES: &[Example] = &[





    Example {
        name: "minimal-json",
        description: "The same idea in JSON-schema form: canvas plus rect and text layers.",
        format: "json",
        tags: &["basics", "json"],
        source: r##"{
  "canvas": { "width": 1280, "height": 720, "fps": 30, "duration_secs": 3.0, "background": "#0F172A" },
  "layers": [
    { "type": "rect", "x": 0, "y": 0, "width": 1280, "height": 720, "color": "#0F172A" },
    { "type": "text", "x": 120, "y": 300, "content": "Hello from rustren",
      "font_size": 64, "font_weight": "bold", "color": "#FFFFFF", "max_width": 900 }
  ]
}
"##,
    },
];

/// Look an example up by name.
pub fn find(name: &str) -> Option<&'static Example> {
    EXAMPLES.iter().find(|e| e.name == name)
}

/// Examples filtered by an optional tag, in declaration order.
pub fn by_tag(tag: Option<&str>) -> Vec<&'static Example> {
    match tag {
        Some(tag) => EXAMPLES.iter().filter(|e| e.tags.contains(&tag)).collect(),
        None => EXAMPLES.iter().collect(),
    }
}

/// Names of every distinct tag, for `structured` listings and error hints.
pub fn all_tags() -> Vec<&'static str> {
    let mut tags: Vec<&'static str> = EXAMPLES
        .iter()
        .flat_map(|e| e.tags.iter().copied())
        .collect();
    tags.sort_unstable();
    tags.dedup();
    tags
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_non_empty() {
        let mut names: Vec<_> = EXAMPLES.iter().map(|e| e.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), EXAMPLES.len());
        assert!(
            EXAMPLES
                .iter()
                .all(|e| !e.name.is_empty() && !e.source.is_empty())
        );
    }

    #[test]
    fn every_example_compiles_and_validates() {
        for example in EXAMPLES {
            let scene = crate::compilers::json::parse_json_scene_with_base(
                example.source,
                None,
                std::path::Path::new("example.json"),
            )
            .unwrap_or_else(|e| panic!("{} does not compile: {e:#}", example.name));
            crate::capabilities::validate_scene_capabilities(&scene)
                .unwrap_or_else(|e| panic!("{} fails capabilities: {e:#}", example.name));
            assert!(!scene.layers.is_empty(), "{} has no layers", example.name);
        }
    }

    #[test]
    fn json_example_has_no_unknown_fields() {
        for example in EXAMPLES.iter().filter(|e| e.format == "json") {
            crate::lint::validate_no_unknown_fields(example.source)
                .unwrap_or_else(|e| panic!("{} has unknown fields: {e:#}", example.name));
        }
    }
}
