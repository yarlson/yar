use std::{fs, io, path::Path};

use crate::invocation;

const GUIDE: &str = include_str!("../../../docs/llms.txt");
const LANGUAGE: &str = include_str!("../../../docs/YAR.md");
const STDLIB: &str = include_str!("../../../docs/stdlib.md");
const TOOL: &str = include_str!("../../../docs/cli.md");
const STYLE: &str = include_str!("../../../docs/language/the-yar-code.md");
const SKILL: &str = include_str!("../../../skills/yar/SKILL.md");

const PAGES: &[(&str, &str)] = &[
    ("language", LANGUAGE),
    ("stdlib", STDLIB),
    ("tool", TOOL),
    ("style", STYLE),
];

const PROJECT_INSTRUCTIONS: &str = "\
# Instructions for coding agents

This project is written in Yar, a language that is not in your training data.

- Before you read or write a `.yar` file, run `yar docs`. It prints the guide for
  the installed version. Do not write Yar from memory of another language.
- Before you use a feature or a library package, read its topic, for example
  `yar docs errors ownership std/http`.
- Run `yar check` after each change, and `yar test` before you finish.
";

pub fn guide() -> String {
    let (guide, _) = GUIDE.split_once("\n## ").unwrap_or((GUIDE, ""));
    format!(
        "{}\n\n## Topics of yar {}\n\n{}",
        guide.trim_end(),
        invocation::version(),
        topics()
    )
}

pub fn topic(name: &str) -> Option<String> {
    if let Some((_, text)) = PAGES.iter().find(|(page, _)| *page == name) {
        return Some((*text).to_string());
    }
    let package = name.strip_prefix("std/");
    let found: Vec<String> = PAGES
        .iter()
        .filter(|(page, _)| package.is_none() || *page == "stdlib")
        .flat_map(|(_, page)| sections(page))
        .filter(|section| {
            slug(section.title) == package.unwrap_or(name)
                && (package.is_none() || section.level == 2)
        })
        .map(|section| section.text)
        .collect();
    (!found.is_empty()).then(|| found.join("\n"))
}

pub fn topics() -> String {
    let list = |page: &str, prefix: &str| {
        sections(page)
            .iter()
            .filter(|section| section.level == 2 && section.title != "Contents")
            .map(|section| format!("{prefix}{}", slug(section.title)))
            .collect::<Vec<_>>()
            .join(" ")
    };
    format!(
        "Run `yar docs <topic>...` with one or more topics.\n\n\
         - Language: {}\n\
         - Library: {}\n\
         - Tool: {}\n\
         - Complete pages: language stdlib tool style\n",
        list(LANGUAGE, ""),
        list(STDLIB, "std/"),
        list(TOOL, "")
    )
}

/// Writes the files that point coding agents to `yar docs`, and returns the
/// paths that it created. A file that exists stays as it is.
pub fn write_agent_files(root: &Path) -> io::Result<Vec<&'static str>> {
    let mut created = Vec::new();
    for (path, content) in [
        ("AGENTS.md", PROJECT_INSTRUCTIONS),
        ("CLAUDE.md", "@AGENTS.md\n"),
        (".agents/skills/yar/SKILL.md", SKILL),
        (".claude/skills/yar/SKILL.md", SKILL),
    ] {
        let target = root.join(path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        match fs::File::create_new(&target) {
            Ok(mut file) => {
                io::Write::write_all(&mut file, content.as_bytes())?;
                created.push(path);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Ok(created)
}

struct Section<'a> {
    level: usize,
    title: &'a str,
    text: String,
}

fn sections(page: &str) -> Vec<Section<'_>> {
    let mut sections: Vec<Section<'_>> = Vec::new();
    let mut fenced = false;
    for line in page.lines() {
        if line.starts_with("```") {
            fenced = !fenced;
        }
        let level = line.bytes().take_while(|byte| *byte == b'#').count();
        let is_heading = !fenced && level >= 2 && line[level..].starts_with(' ');
        if is_heading {
            sections.push(Section {
                level,
                title: line[level..].trim(),
                text: String::new(),
            });
        }
        let mut child = usize::MAX;
        for section in sections.iter_mut().rev() {
            if section.level < child {
                section.text.push_str(line);
                section.text.push('\n');
                child = section.level;
            }
            if section.level == 2 {
                break;
            }
        }
    }
    sections
}

fn slug(title: &str) -> String {
    title
        .chars()
        .filter(|character| character.is_alphanumeric() || matches!(character, ' ' | '-'))
        .map(|character| match character {
            ' ' => '-',
            other => other.to_ascii_lowercase(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_section_contains_its_subsections_and_stops_at_the_next_heading() {
        let page =
            "# P\nintro\n## One\na\n### Sub one\nb\n```\n## code\n```\n### Sub two\nc\n## Two\nd\n";
        let sections = sections(page);
        let text = |title| {
            &sections
                .iter()
                .find(|section| section.title == title)
                .unwrap()
                .text
        };
        assert_eq!(
            text("One"),
            "## One\na\n### Sub one\nb\n```\n## code\n```\n### Sub two\nc\n"
        );
        assert_eq!(text("Sub one"), "### Sub one\nb\n```\n## code\n```\n");
        assert_eq!(text("Two"), "## Two\nd\n");
        assert_eq!(sections.len(), 4);
    }
}
