//! Guards `skills/manifest.json` parity across the repository's `skills/` directory,
//! `scripts/install.sh`, `scripts/install.ps1`, and `README.md`.

use std::collections::BTreeSet;
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(root().join(rel))
        .unwrap_or_else(|e| panic!("failed to read {rel}: {e}"))
}

#[test]
fn skills_manifest_matches_repo_directory_installers_and_readme() {
    let manifest: serde_json::Value = serde_json::from_str(&read("skills/manifest.json"))
        .expect("skills/manifest.json must be valid JSON");

    // 1. Core skill & docs exist on disk.
    let core_path = manifest["core_skill"]["path"]
        .as_str()
        .expect("core_skill.path");
    assert!(
        root().join(core_path).is_file(),
        "missing core skill {core_path}"
    );
    for doc in manifest["core_skill"]["docs"]
        .as_array()
        .expect("core_skill.docs")
    {
        let doc_path = doc.as_str().expect("doc string");
        assert!(
            root().join(doc_path).is_file(),
            "missing core doc {doc_path}"
        );
    }

    // 2. Exact set equality between `skills/manifest.json` and `skills/*/SKILL.md` on disk.
    let manifest_genres: BTreeSet<String> = manifest["genre_skills"]
        .as_array()
        .expect("genre_skills array")
        .iter()
        .map(|entry| {
            let name = entry["name"].as_str().expect("skill name").to_string();
            let path = entry["path"].as_str().expect("skill path");
            assert_eq!(path, format!("skills/{name}/SKILL.md"));
            assert!(
                root().join(path).is_file(),
                "manifest entry `{name}` points to missing file `{path}`"
            );
            assert!(
                !entry["description"].as_str().unwrap_or("").is_empty(),
                "manifest entry `{name}` must have a non-empty description"
            );
            name
        })
        .collect();

    let disk_genres: BTreeSet<String> = std::fs::read_dir(root().join("skills"))
        .expect("read skills/")
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir() && e.path().join("SKILL.md").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();

    assert_eq!(
        manifest_genres, disk_genres,
        "skills/manifest.json drifted from skills/*/SKILL.md on disk"
    );

    // 3. `scripts/install.sh` fetches manifest, pins to release tag (never unpinned `main`), & verifies SHA-256.
    let install_sh = read("scripts/install.sh");
    assert!(
        install_sh.contains("skills/manifest.json"),
        "scripts/install.sh must read skills/manifest.json"
    );
    assert!(
        !install_sh.contains("raw.githubusercontent.com/${REPO}/main"),
        "scripts/install.sh must pin skills to the resolved release tag, not unpinned main"
    );
    assert!(
        install_sh.contains("SHA256SUMS.txt"),
        "scripts/install.sh must verify SHA256SUMS.txt"
    );
    for genre in &manifest_genres {
        assert!(
            install_sh.contains(genre),
            "scripts/install.sh fallback list is missing genre skill `{genre}`"
        );
    }

    // 4. `scripts/install.ps1` fetches manifest, pins to release tag (never unpinned `main`), & verifies SHA-256.
    let install_ps1 = read("scripts/install.ps1");
    assert!(
        install_ps1.contains("skills/manifest.json"),
        "scripts/install.ps1 must read skills/manifest.json"
    );
    assert!(
        !install_ps1.contains("raw.githubusercontent.com/$Repo/main"),
        "scripts/install.ps1 must pin skills to the resolved release tag, not unpinned main"
    );
    assert!(
        install_ps1.contains("SHA256SUMS.txt"),
        "scripts/install.ps1 must verify SHA256SUMS.txt"
    );
    for genre in &manifest_genres {
        assert!(
            install_ps1.contains(genre),
            "scripts/install.ps1 fallback list is missing genre skill `{genre}`"
        );
    }

    // 5. `README.md` references manifest and, when populated, accurate count & every genre skill.
    let readme = read("README.md");
    assert!(
        readme.contains("skills/manifest.json"),
        "README.md must reference skills/manifest.json"
    );
    if !manifest_genres.is_empty() {
        let expected_phrase = if manifest_genres.len() == 1 {
            "1 genre skill".to_string()
        } else {
            format!("all {} genre skills", manifest_genres.len())
        };
        assert!(
            readme.contains(&expected_phrase),
            "README.md genre skill count is out of sync with skills/manifest.json ({})",
            manifest_genres.len()
        );
        for genre in &manifest_genres {
            assert!(
                readme.contains(&format!("`{genre}`")),
                "README.md is missing genre skill `{genre}`"
            );
        }
    }
}
