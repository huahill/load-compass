//! Repository maintenance tasks (Keep a Changelog validation, release archival, and note rendering).

use chrono::{NaiveDate, Utc};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::path::Path;
use std::process;

const VERSION_PATTERN: &str = r"(?:0|[1-9]\d*)(?:\.(?:0|[1-9]\d*)){2}";
const TYPES: [&str; 6] = [
    "Security",
    "Removed",
    "Changed",
    "Deprecated",
    "Fixed",
    "Added",
];
const UNRELEASED: &str = "## [Unreleased]";

#[derive(Debug)]
struct ParsedChangelog {
    order: Vec<String>,
    entries: HashMap<String, String>,
    links: HashMap<String, String>,
}

fn fail(message: impl AsRef<str>) -> Result<(), String> {
    Err(format!("CHANGELOG.md: {}", message.as_ref()))
}

fn parse(text: &str) -> Result<ParsedChangelog, String> {
    let marker = "\n[Unreleased]: ";
    let Some(marker_pos) = text.find(marker) else {
        return Err("CHANGELOG.md: missing title or Unreleased link".into());
    };
    let content = &text[..marker_pos];
    let footer = &text[marker_pos + 1..];
    if !content.starts_with("# Changelog\n") {
        return Err("CHANGELOG.md: missing title or Unreleased link".into());
    }

    let link_re = Regex::new(r"(?m)^\[([^\]]+)\]: (https://\S+)$").unwrap();
    let mut links = HashMap::new();
    for caps in link_re.captures_iter(footer) {
        let name = caps[1].to_string();
        let url = caps[2].to_string();
        if links.contains_key(&name) {
            return Err(format!("CHANGELOG.md: duplicate link for {name}"));
        }
        links.insert(name, url);
    }

    let heading_re = Regex::new(&format!(
        r"^\[({VERSION_PATTERN})\] - (\d{{4}}-\d{{2}}-\d{{2}})(?: \[YANKED\])?$"
    ))
    .unwrap();
    let bullet_re = Regex::new(r"(?m)^- \S").unwrap();

    let mut order = Vec::new();
    let mut entries = HashMap::new();
    let section_re = Regex::new(r"(?m)^## ").unwrap();
    let block_re = Regex::new(r"(?m)^### ").unwrap();
    let section_starts: Vec<usize> = section_re.find_iter(content).map(|m| m.end()).collect();
    for (idx, start) in section_starts.iter().enumerate() {
        let end = section_starts
            .get(idx + 1)
            .map(|next| next - 3)
            .unwrap_or(content.len());
        let section = &content[*start..end];
        let (title, body) = match section.find('\n') {
            Some(nl) => (&section[..nl], &section[nl + 1..]),
            None => (section, ""),
        };
        let name = if entries.is_empty() {
            if format!("## {title}") != UNRELEASED {
                return Err("CHANGELOG.md: Unreleased must come first".into());
            }
            "Unreleased".to_string()
        } else {
            let Some(caps) = heading_re.captures(title) else {
                return Err(format!("CHANGELOG.md: invalid release heading {title}"));
            };
            let ver = caps[1].to_string();
            let day = &caps[2];
            NaiveDate::parse_from_str(day, "%Y-%m-%d")
                .map_err(|_| format!("CHANGELOG.md: invalid release date {day}"))?;
            ver
        };
        if !links.contains_key(&name) || entries.contains_key(&name) {
            return Err(format!(
                "CHANGELOG.md: missing link or duplicate heading for {name}"
            ));
        }

        let block_starts: Vec<usize> = block_re.find_iter(body).map(|m| m.end()).collect();
        if block_starts.is_empty() && !(name == "Unreleased" && body.trim().is_empty()) {
            return Err(format!("CHANGELOG.md: no changes for {name}"));
        }

        let mut seen = HashSet::new();
        for (b_idx, b_start) in block_starts.iter().enumerate() {
            let b_end = block_starts
                .get(b_idx + 1)
                .map(|next| next - 4)
                .unwrap_or(body.len());
            let block = &body[*b_start..b_end];
            let (kind, items) = match block.find('\n') {
                Some(nl) => (&block[..nl], &block[nl + 1..]),
                None => (block, ""),
            };
            if !TYPES.contains(&kind) || seen.contains(kind) {
                return Err(format!("CHANGELOG.md: unknown or duplicate type {kind}"));
            }
            if !bullet_re.is_match(items) {
                return Err(format!("CHANGELOG.md: empty {kind} in {name}"));
            }
            seen.insert(kind.to_string());
        }
        order.push(name.clone());
        entries.insert(name, body.trim().to_string());
    }

    if entries.len() < 2 {
        return Err("CHANGELOG.md: expected Unreleased and a dated release".into());
    }
    let latest = &order[1];
    let unreleased_url = links
        .get("Unreleased")
        .ok_or_else(|| "CHANGELOG.md: missing Unreleased link".to_string())?;
    let cmp_re =
        Regex::new(r"^(https://github\.com/[^/]+/[^/]+)/compare/([^/]+)\.\.\.main$").unwrap();
    let Some(caps) = cmp_re.captures(unreleased_url) else {
        return Err("CHANGELOG.md: invalid Unreleased comparison".into());
    };
    let repo = &caps[1];
    let base = &caps[2];
    let sha_re = Regex::new(r"^[a-f0-9]{40}$").unwrap();
    let latest_url = &links[latest];
    let matches_tag = base == format!("v{latest}") && latest_url.ends_with(&format!("...{base}"));
    let matches_commit = sha_re.is_match(base) && latest_url == &format!("{repo}/commit/{base}");
    if !(matches_tag || matches_commit) {
        return Err("CHANGELOG.md: Unreleased must start from the latest entry".into());
    }

    Ok(ParsedChangelog {
        order,
        entries,
        links,
    })
}

fn parse_version_tuple(version: &str) -> Result<(u64, u64, u64), String> {
    let ver_re = Regex::new(&format!("^{VERSION_PATTERN}$")).unwrap();
    if !ver_re.is_match(version) {
        return Err("CHANGELOG.md: expected a new X.Y.Z version".into());
    }
    let parts: Vec<u64> = version
        .split('.')
        .map(|p| p.parse::<u64>().map_err(|_| "invalid version".to_string()))
        .collect::<Result<_, _>>()?;
    Ok((parts[0], parts[1], parts[2]))
}

fn archive(text: &str, version: &str, day: NaiveDate) -> Result<String, String> {
    let parsed = parse(text)?;
    let requested = parse_version_tuple(version)?;
    if parsed.links.contains_key(version) {
        return Err("CHANGELOG.md: expected a new X.Y.Z version".into());
    }
    let latest = &parsed.order[1];
    let latest_tuple = parse_version_tuple(latest)?;
    if requested <= latest_tuple {
        return Err(format!(
            "CHANGELOG.md: expected a version newer than {latest}"
        ));
    }
    if parsed.entries["Unreleased"].is_empty() {
        return Err("CHANGELOG.md: add notable changes before preparing a release".into());
    }
    let unreleased_link = &parsed.links["Unreleased"];
    let previous = unreleased_link.strip_suffix("...main").unwrap();
    let repo = previous.split("/compare/").next().unwrap();

    let mut result = text.replacen(
        UNRELEASED,
        &format!(
            "{UNRELEASED}\n\n## [{version}] - {}",
            day.format("%Y-%m-%d")
        ),
        1,
    );
    let old_link_line = format!("[Unreleased]: {unreleased_link}");
    let new_link_lines = format!(
        "[Unreleased]: {repo}/compare/v{version}...main\n[{version}]: {previous}...v{version}"
    );
    result = result.replacen(&old_link_line, &new_link_lines, 1);
    parse(&result)?;
    Ok(result)
}

fn notes(text: &str, tag: &str) -> Result<String, String> {
    let parsed = parse(text)?;
    let tag_re = Regex::new(&format!(r"^v{VERSION_PATTERN}(?:-[\w.-]+)?$")).unwrap();
    if !tag_re.is_match(tag) {
        return Err("CHANGELOG.md: expected a version tag".into());
    }
    let name = if tag.contains('-') {
        "Unreleased"
    } else {
        &tag[1..]
    };
    let Some(body) = parsed.entries.get(name).filter(|b| !b.is_empty()) else {
        return Err(format!("CHANGELOG.md: missing changes for {tag}"));
    };
    let mut url = parsed.links[name].clone();
    if name == "Unreleased" {
        if let Some(prefix) = url.strip_suffix("main") {
            url = format!("{prefix}{tag}");
        }
    }
    let repo = parsed.links["Unreleased"]
        .split("/compare/")
        .next()
        .unwrap();
    Ok(format!(
        "{body}\n\n[Full changes]({url}) · [Contributors]({repo}/graphs/contributors)"
    ))
}

fn run() -> Result<(), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some("changelog") {
        return fail("usage: cargo xtask changelog <check | prepare X.Y.Z [--date YYYY-MM-DD] | notes vX.Y.Z>");
    }
    let Some(cmd) = args.get(1).map(String::as_str) else {
        return fail("missing changelog subcommand (check, prepare, notes)");
    };
    let path = Path::new("CHANGELOG.md");
    let text = fs::read_to_string(path).map_err(|e| format!("failed to read CHANGELOG.md: {e}"))?;

    match cmd {
        "check" => {
            parse(&text)?;
            Ok(())
        }
        "prepare" => {
            let Some(version) = args.get(2) else {
                return fail("prepare requires an X.Y.Z version");
            };
            let day = if args.get(3).map(String::as_str) == Some("--date") {
                let Some(raw) = args.get(4) else {
                    return fail("--date requires YYYY-MM-DD");
                };
                NaiveDate::parse_from_str(raw, "%Y-%m-%d")
                    .map_err(|_| format!("invalid --date value: {raw}"))?
            } else {
                Utc::now().date_naive()
            };
            let updated = archive(&text, version, day)?;
            fs::write(path, updated).map_err(|e| format!("failed to write CHANGELOG.md: {e}"))?;
            Ok(())
        }
        "notes" => {
            let Some(tag) = args.get(2) else {
                return fail("notes requires a tag like v0.1.0");
            };
            println!("{}", notes(&text, tag)?);
            Ok(())
        }
        other => fail(format!("unknown changelog subcommand: {other}")),
    }
}

fn main() {
    if let Err(err) = run() {
        eprintln!("{err}");
        process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const LOG: &str = "\
# Changelog

## [Unreleased]

### Added

- New option.

## [1.0.0] - 2025-12-31

### Fixed

- Old issue.

[Unreleased]: https://github.com/example/project/compare/v1.0.0...main
[1.0.0]: https://github.com/example/project/compare/v0.9.0...v1.0.0
";

    fn sample_day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 1, 1).unwrap()
    }

    #[test]
    fn repository_changelog_is_valid() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("CHANGELOG.md");
        let text = fs::read_to_string(path).unwrap();
        parse(&text).unwrap();
    }

    #[test]
    fn rollover_preserves_history_and_renders_only_requested_notes() {
        let updated = archive(LOG, "1.1.0", sample_day()).unwrap();
        assert!(updated.contains("## [Unreleased]\n\n## [1.1.0] - 2026-01-01"));
        assert!(updated.contains("/compare/v1.1.0...main"));
        assert_eq!(
            notes(LOG, "v1.0.0").unwrap(),
            notes(&updated, "v1.0.0").unwrap()
        );
        let body = notes(&updated, "v1.1.0").unwrap();
        assert!(body.contains("New option."));
        assert!(body.contains("/compare/v1.0.0...v1.1.0"));
        assert!(!body.contains("Old issue."));
        assert!(!body.contains("...main"));
        assert!(!body.contains("Unreleased"));
        assert!(archive(&updated, "1.2.0", sample_day()).is_err());
    }

    #[test]
    fn prerelease_uses_pending_changes_without_archiving() {
        let body = notes(LOG, "v1.1.0-RC1").unwrap();
        assert!(body.contains("/compare/v1.0.0...v1.1.0-RC1"));
        assert!(!body.contains("Old issue."));
    }

    #[test]
    fn rejects_invalid_or_duplicate_releases_and_missing_notes() {
        for version in ["0.9.9", "1.0.0", "1.0", "v1.0.1", "01.2.0"] {
            assert!(
                archive(LOG, version, sample_day()).is_err(),
                "expected error for version {version}"
            );
        }
        assert!(notes(LOG, "v1.2.0").is_err());
    }

    #[test]
    fn rejects_broken_structure() {
        let cases = [
            LOG.replace("v1.0.0...main", "v0.9.0...main"),
            LOG.replace("Added", "Misc"),
            LOG.replace("- New option.", ""),
            LOG.replace("[1.0.0]:", "[0.0.0]:"),
            LOG.replace("Unreleased", "Next"),
            LOG.replace("### Fixed", "### Fixed\n\n- First.\n\n### Fixed"),
        ];
        for bad in cases {
            assert!(parse(&bad).is_err(), "expected parse failure for:\n{bad}");
        }
    }
}
