use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

fn repo_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn claude_md_links_to_agents_md() -> Result<(), String> {
    let root = repo_root();
    let claude = root.join("CLAUDE.md");
    let agents = root.join("AGENTS.md");

    assert!(agents.is_file(), "AGENTS.md must exist");

    #[cfg(unix)]
    {
        let meta = fs::symlink_metadata(&claude).map_err(|err| err.to_string())?;
        assert!(meta.file_type().is_symlink(), "CLAUDE.md must be a symlink");
        let target = fs::read_link(&claude).map_err(|err| err.to_string())?;
        assert_eq!(target, Path::new("AGENTS.md"));
    }

    #[cfg(not(unix))]
    {
        let claude_text = fs::read_to_string(&claude).map_err(|err| err.to_string())?;
        let agents_text = fs::read_to_string(&agents).map_err(|err| err.to_string())?;
        assert!(
            claude_text == agents_text || claude_text.trim() == "AGENTS.md",
            "CLAUDE.md must match AGENTS.md"
        );
    }

    Ok(())
}

#[test]
fn every_just_recipe_named_in_agents_md_exists_in_justfile() -> Result<(), String> {
    let root = repo_root();
    let agents = fs::read_to_string(root.join("AGENTS.md")).map_err(|err| err.to_string())?;
    let justfile = fs::read_to_string(root.join("justfile")).map_err(|err| err.to_string())?;

    let mut defined = BTreeSet::new();
    for line in justfile.lines() {
        if line.starts_with(' ') || line.starts_with('\t') || line.starts_with('#') {
            continue;
        }
        if let Some((head, _)) = line.split_once(':')
            && let Some(name) = head.split_whitespace().next()
            && !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        {
            defined.insert(name.to_owned());
        }
    }

    let mut referenced = BTreeSet::new();
    let mut rest = agents.as_str();
    while let Some(pos) = rest.find("`just ") {
        let after = &rest[pos + 6..];
        if let Some(end) = after.find('`') {
            let cmd = &after[..end];
            if let Some(recipe) = cmd.split_whitespace().next()
                && !recipe.is_empty()
            {
                referenced.insert(recipe.to_owned());
            }
            rest = &after[end + 1..];
        } else {
            break;
        }
    }

    assert!(
        !referenced.is_empty(),
        "AGENTS.md must document at least one just recipe"
    );

    for recipe in referenced {
        assert!(
            defined.contains(&recipe),
            "AGENTS.md references `just {recipe}`, which is missing from justfile (defined: {defined:?})"
        );
    }

    Ok(())
}
