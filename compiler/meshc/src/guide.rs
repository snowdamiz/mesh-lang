use mesh_diagnostics::{closest, Code, Diagnostic};
use sha2::{Digest, Sha256};

#[cfg(test)]
#[path = "../skill_validation.rs"]
mod skill_validation;

include!(concat!(env!("OUT_DIR"), "/guide_files.rs"));

pub(crate) fn files() -> impl Iterator<Item = (&'static str, &'static [u8])> {
    FILES
        .iter()
        .map(|(name, content)| (*name, content.as_bytes()))
}

pub(crate) fn digest<'a>(files: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> String {
    let mut hash = Sha256::new();
    for (name, bytes) in files {
        hash.update((name.len() as u64).to_le_bytes());
        hash.update(name.as_bytes());
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    }
    format!("{:x}", hash.finalize())
}

pub(crate) fn show(topic: Option<&str>) -> Result<(), Diagnostic> {
    let path = topic
        .map(|topic| format!("references/{topic}.md"))
        .unwrap_or_else(|| "SKILL.md".to_owned());
    let body = FILES
        .iter()
        .find_map(|(name, body)| (*name == path).then_some(*body))
        .ok_or_else(|| unknown_topic(topic.unwrap_or_default()))?;
    println!(
        "Mesh {} guide (SHA-256 {})\n",
        env!("CARGO_PKG_VERSION"),
        digest(files())
    );
    // The index's metadata is for agent hosts. The CLI prints the Markdown body.
    print!(
        "{}",
        body.strip_prefix("---\n")
            .and_then(|rest| rest.split_once("\n---\n"))
            .map_or(body, |(_, body)| body.trim_start_matches('\n'))
    );
    Ok(())
}

fn unknown_topic(topic: &str) -> Diagnostic {
    let diagnostic = Diagnostic::new(
        Code::UnknownGuideTopic,
        format!("unknown guide topic '{topic}'"),
    );
    let topic = topic.to_ascii_lowercase();
    let digits = topic.strip_prefix("cfg").or_else(|| {
        topic
            .as_bytes()
            .first()
            .filter(|byte| byte.is_ascii_alphabetic())
            .map(|_| &topic[1..])
    });
    if digits
        .is_some_and(|digits| digits.len() == 4 && digits.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return diagnostic.with_repair(format!(
            "Run `meshc explain {}`.",
            topic.to_ascii_uppercase()
        ));
    }
    let topics = FILES
        .iter()
        .filter_map(|(name, _)| name.strip_prefix("references/")?.strip_suffix(".md"));
    if let Some(suggestion) = closest(&topic, topics, 3) {
        return diagnostic.with_repair(format!(
            "Run `meshc guide {suggestion}`, or run `meshc guide` to list topics."
        ));
    }
    diagnostic
}

#[cfg(test)]
mod tests {
    use mesh_diagnostics::{docs, Code};

    use super::{files, skill_validation};

    #[test]
    fn embedded_skill_matches_catalog() {
        let embedded = files()
            .find(|(path, _)| *path == "references/diagnostics.md")
            .expect("embed the diagnostic reference")
            .1;
        assert_eq!(std::str::from_utf8(embedded).unwrap(), docs::skill_page());
    }

    #[test]
    fn every_catalog_topic_is_embedded() {
        for code in Code::all() {
            if let Some(topic) = code.info().topic {
                let reference = format!("references/{topic}.md");
                assert!(
                    files().any(|(path, _)| path == reference),
                    "{} points to a missing guide topic: {topic}",
                    code.id(),
                );
            }
        }
    }

    #[test]
    fn skill_validation_handles_valid_markdown_forms() {
        let known = vec![
            "SKILL.md".to_owned(),
            "references/syntax.md".to_owned(),
            "references/types.md".to_owned(),
        ];
        let md = concat!(
            "# Title\n\n",
            "Prose with ](missing.md) and inline `x](not-a-link)` and `` `a](bad)` `` and \\[x\\](escaped).\n\n",
            "<!-- [hidden](types.md) -->\n\n",
            "    [indented-code](missing.md)\n\n",
            "~~~mesh\n[nope](missing.md)\n~~~\n\n",
            "See [multi\nline](types.md#core \"title with ) paren\") and [index][idx].\n\n",
            "[idx]:\n  ../SKILL.md\n"
        );
        let targets = skill_validation::validate_markdown_links("references/syntax.md", md, &known);
        assert!(targets.contains("references/types.md"));
        assert!(targets.contains("SKILL.md"));
    }

    #[test]
    fn skill_validation_ignores_comments_and_indented_code_for_topic_coverage() {
        let known = vec!["SKILL.md".to_owned(), "references/syntax.md".to_owned()];
        let index = concat!(
            "---\nname: mesh\ndescription: [syntax](references/syntax.md)\n---\n\n",
            "<!-- [syntax](references/syntax.md) -->\n\n",
            "    [syntax](references/syntax.md)\n\n",
            "# Mesh\n"
        );
        let body = skill_validation::parse_frontmatter(index);
        let targets = skill_validation::validate_markdown_links("SKILL.md", body, &known);
        assert!(!targets.contains("references/syntax.md"));
    }

    #[test]
    #[should_panic(expected = "broken link")]
    fn skill_validation_rejects_broken_link_after_quoted_paren_title() {
        let known = vec![
            "SKILL.md".to_owned(),
            "references/syntax.md".to_owned(),
            "references/types.md".to_owned(),
        ];
        let md = "See [ok](types.md \"has ) paren\") and [bad](missing.md).\n";
        skill_validation::validate_markdown_links("references/syntax.md", md, &known);
    }

    #[test]
    #[should_panic(expected = "broken link")]
    fn skill_validation_rejects_broken_multiline_reference_definition() {
        let known = vec!["SKILL.md".to_owned(), "references/syntax.md".to_owned()];
        let md = "See [bad][ref].\n\n[ref]:\n  missing.md\n";
        skill_validation::validate_markdown_links("references/syntax.md", md, &known);
    }

    #[test]
    #[should_panic(expected = "broken link")]
    fn skill_validation_rejects_non_references_broken_link_in_index() {
        let known = vec!["SKILL.md".to_owned(), "references/syntax.md".to_owned()];
        let body = "# Mesh\n\nSee [bad](other.md).\n";
        skill_validation::validate_markdown_links("SKILL.md", body, &known);
    }

    #[test]
    #[should_panic(expected = "non-empty description")]
    fn skill_validation_rejects_quoted_empty_description() {
        let index = "---\nname: mesh\ndescription: \"\"\n---\n\n# Mesh\n";
        skill_validation::parse_frontmatter(index);
    }

    #[test]
    #[should_panic(expected = "non-empty description")]
    fn skill_validation_rejects_yaml_null_description() {
        let index = "---\nname: mesh\ndescription: null\n---\n\n# Mesh\n";
        skill_validation::parse_frontmatter(index);
    }

    #[test]
    #[should_panic(expected = "non-empty description")]
    fn skill_validation_rejects_comment_only_description() {
        let index = "---\nname: mesh\ndescription: # comment\n---\n\n# Mesh\n";
        skill_validation::parse_frontmatter(index);
    }

    #[test]
    #[should_panic(expected = "duplicate frontmatter key")]
    fn skill_validation_rejects_duplicate_name_key() {
        let index = "---\nname: mesh\nname: other\ndescription: valid\n---\n\n# Mesh\n";
        skill_validation::parse_frontmatter(index);
    }

    #[test]
    #[should_panic(expected = "must close")]
    fn skill_validation_rejects_horizontal_rule_after_blank_line() {
        let index = "---\nname: mesh\ndescription: valid\n\n# Mesh\n\n---\n";
        skill_validation::parse_frontmatter(index);
    }
}
