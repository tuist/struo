use std::{collections::BTreeMap, fmt::Write, sync::LazyLock};

use anyhow::{bail, ensure, Result};
use serde::Serialize;

use crate::{cli::Output, reference};

static PAGES: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/docs.json.zst"));
    let decoder = zstd::Decoder::new(&bytes[..]).expect("embedded docs archive");
    let mut pages: BTreeMap<String, String> =
        serde_json::from_reader(decoder).expect("embedded docs pages");
    for (id, body) in reference::cli_pages() {
        pages.insert(format!("reference/{}", id.trim_end_matches("/index")), body);
    }
    pages.insert(
        "reference/mcp/tools".into(),
        reference::render_mcp_tools_page(),
    );
    pages
});

#[derive(Serialize)]
pub(crate) struct Search {
    matches: Vec<Hit>,
}

#[derive(Serialize)]
struct Hit {
    id: String,
    title: String,
    excerpt: String,
}

#[derive(Serialize)]
pub(crate) struct Page<'a> {
    id: &'a str,
    markdown: &'static str,
}

pub(crate) async fn run(output: Output, query: Option<&str>, page: Option<&str>) -> Result<()> {
    match (query, page) {
        (Some(query), None) => {
            let result = search(query)?;
            super::write_body(
                output,
                || {
                    if result.matches.is_empty() {
                        return "No documentation matched. Try fewer keywords.\n".into();
                    }
                    let mut out = String::new();
                    for hit in &result.matches {
                        writeln!(out, "{}  [{}]\n  {}", hit.title, hit.id, hit.excerpt).unwrap();
                    }
                    out.push_str("\nRead with: struo query docs --page <id>\n");
                    out
                },
                &result,
            )
            .await
        }
        (None, Some(id)) => {
            let page = read(id)?;
            super::write_body(output, || page.markdown.to_owned(), &page).await
        }
        _ => bail!("use `struo query docs \"remote cache\"` or `struo query docs --page <id>`"),
    }
}

struct Section {
    id: String,
    title: String,
    start: usize,
    level: usize,
}

fn sections(id: &str, body: &str) -> Vec<Section> {
    let mut result = Vec::new();
    let mut offset = 0;
    let mut fence = None;
    let mut counts = BTreeMap::new();
    for line in body.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let trimmed = line.trim();
        if let Some(marker) = fence {
            if trimmed.starts_with(marker) {
                fence = None;
            }
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fence = Some(&trimmed[..3]);
            continue;
        }
        let level = line.bytes().take_while(|&b| b == b'#').count();
        if !(1..=6).contains(&level) || !line[level..].starts_with(' ') {
            continue;
        }
        let title = line[level..].trim().replace('`', "");
        let key = if result.is_empty() {
            id.to_owned()
        } else {
            let slug = title
                .to_lowercase()
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("-");
            let count = counts.entry(slug.clone()).or_insert(0);
            *count += 1;
            if *count == 1 {
                format!("{id}#{slug}")
            } else {
                format!("{id}#{slug}-{count}")
            }
        };
        result.push(Section {
            id: key,
            title,
            start,
            level,
        });
    }
    result
}

pub(crate) fn read(id: &str) -> Result<Page<'_>> {
    let (path, anchor) = id
        .split_once('#')
        .map_or((id, false), |(path, _)| (path, true));
    if let Some(body) = PAGES.get(path) {
        if !anchor {
            return Ok(Page { id, markdown: body });
        }
        let mut headings = sections(path, body).into_iter();
        if let Some(section) = headings.find(|s| s.id == id) {
            let end = headings
                .find(|s| s.level <= section.level)
                .map_or(body.len(), |s| s.start);
            return Ok(Page {
                id,
                markdown: &body[section.start..end],
            });
        }
    }
    bail!("unknown documentation ID; use an id from `struo query docs <query>`")
}

// A single insertion, deletion, substitution or adjacent transposition.
fn near(a: &str, b: &str) -> bool {
    if a.len() < 4 || a.len().abs_diff(b.len()) > 1 || !a.is_ascii() || !b.is_ascii() {
        return false;
    }
    let prefix = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a.as_bytes()[prefix..], &b.as_bytes()[prefix..]);
    match a.len().cmp(&b.len()) {
        std::cmp::Ordering::Less => a == &b[1..],
        std::cmp::Ordering::Greater => &a[1..] == b,
        std::cmp::Ordering::Equal => {
            a.is_empty()
                || a[1..] == b[1..]
                || (a.len() >= 2 && a[0] == b[1] && a[1] == b[0] && a[2..] == b[2..])
        }
    }
}

fn score(text: &str, term: &str) -> usize {
    if text == term {
        return 8;
    }
    let singular = term.strip_suffix('s').filter(|s| s.len() >= 4);
    let mut words = text.split(|c: char| !c.is_alphanumeric());
    if words
        .clone()
        .any(|word| word == term || Some(word) == singular)
    {
        return 4;
    }
    if !term.chars().all(char::is_alphanumeric) && text.contains(term) {
        return 4;
    }
    if term.len() >= 4 && words.clone().any(|word| word.starts_with(term)) {
        return 3;
    }
    usize::from(words.any(|word| near(term, word)))
}

fn rank_section(
    query: &str,
    terms: &[&str],
    page_title: &str,
    section: &Section,
    i: usize,
    content: &str,
) -> Option<(usize, usize)> {
    let title = section.title.to_lowercase();
    let text = content.to_lowercase();
    let mut rank = 0;
    let mut matched = 0;
    let mut local_match = false;
    let mut title_match = true;
    for term in terms {
        let mut points = score(&title, term) * 6;
        if points == 0 {
            title_match = false;
            points = score(&text, term);
        }
        local_match |= points > 0;
        if i != 0 {
            points += score(page_title, term) * 4;
        }
        matched += usize::from(points > 0);
        rank += points;
    }
    if !local_match || matched * 2 <= terms.len() {
        return None;
    }
    rank += matched * 40;
    if i == 0 && title_match {
        rank += 30;
    } else if i == 1 {
        rank += 12;
    }
    let phrase = text.find(query);
    let nearby = if terms.len() > 1 && matched == terms.len() && phrase.is_none() {
        text.match_indices(terms[0]).find_map(|(start, _)| {
            let window =
                &text[start..text.floor_char_boundary((start + query.len() + 32).min(text.len()))];
            terms[1..]
                .iter()
                .all(|term| window.contains(term))
                .then_some(start)
        })
    } else {
        None
    };
    if title.contains(query) {
        rank += if i == 0 { 80 } else { 30 };
        if i == 0 && title == query {
            rank += 40;
        }
    } else if phrase.is_some() {
        rank += 32;
    } else if nearby.is_some() {
        rank += 24;
    }
    let offset = if title_match {
        0
    } else {
        phrase
            .or(nearby)
            .or_else(|| terms.iter().filter_map(|term| text.find(term)).min())
            .unwrap_or(0)
    };
    Some((rank, offset))
}

pub(crate) fn search(query: &str) -> Result<Search> {
    ensure!(query.chars().count() <= 256, "use at most 256 characters");
    let query = query
        .trim()
        .trim_end_matches(['?', '.', '!'])
        .to_lowercase();
    let filler = [
        "a", "an", "the", "this", "that", "how", "can", "did", "do", "does", "i", "my", "is", "to",
        "for", "in", "and", "between", "with", "up",
    ];
    let mut terms: Vec<_> = query
        .split_whitespace()
        .filter(|word| !filler.contains(word))
        .collect();
    if terms.is_empty() {
        terms.extend(query.split_whitespace());
    }
    ensure!(!terms.is_empty(), "enter a question or keywords");
    let query = terms.join(" ");
    let mut hits = Vec::new();
    for (id, body) in PAGES.iter() {
        let headings = sections(id, body);
        let page_title = headings[0].title.to_lowercase();
        for (i, section) in headings.iter().enumerate() {
            let end = headings.get(i + 1).map_or(body.len(), |s| s.start);
            let content = body[section.start..end]
                .split_once('\n')
                .map_or("", |(_, s)| s)
                .trim();
            let Some((rank, offset)) =
                rank_section(&query, &terms, &page_title, section, i, content)
            else {
                continue;
            };
            let title = if i == 0 {
                section.title.clone()
            } else {
                format!("{}: {}", headings[0].title, section.title)
            };
            let content = if content.is_empty() {
                let limit = headings[i + 1..]
                    .iter()
                    .find(|s| s.level <= section.level)
                    .map_or(body.len(), |s| s.start);
                body[end..limit]
                    .lines()
                    .find(|line| !line.trim().is_empty() && !line.starts_with('#'))
                    .unwrap_or("")
            } else {
                content
            };
            let start = content.floor_char_boundary(offset.saturating_sub(100).min(content.len()));
            let start = content[..start].rfind(char::is_whitespace).unwrap_or(0);
            let mut excerpt = String::new();
            for word in content[start..].split_whitespace() {
                if excerpt.len() + word.len() > 200 {
                    excerpt.push('…');
                    break;
                }
                if !excerpt.is_empty() {
                    excerpt.push(' ');
                }
                excerpt.push_str(word);
            }
            hits.push((
                rank,
                Hit {
                    id: section.id.clone(),
                    title,
                    excerpt,
                },
            ));
        }
    }
    hits.sort_by_key(|(rank, hit)| (std::cmp::Reverse(*rank), !hit.id.starts_with("guide/")));
    Ok(Search {
        matches: hits.into_iter().take(10).map(|(_, hit)| hit).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_written_and_generated_pages_without_a_workspace() {
        for (query, id) in [
            (
                "incremntal builds",
                "guide/local-execution/incremental-builds",
            ),
            ("struo query docs", "reference/cli/query/docs"),
            ("struo_read_docs", "reference/mcp/tools#struo_read_docs"),
            ("preview affected tests", "examples/affected-tests"),
        ] {
            let result = search(query).unwrap();
            assert_eq!(result.matches[0].id, id);
            assert!(!read(id).unwrap().markdown.is_empty());
        }
        for (query, page) in [
            ("affected tests", "examples/affected-tests"),
            ("how do I run affected tests?", "guide/graph/test-selection"),
        ] {
            let id = &search(query).unwrap().matches[0].id;
            assert_eq!(id.split('#').next(), Some(page));
        }
        assert_eq!(
            search("why did this rebuild").unwrap().matches[0].id,
            "guide/local-execution/incremental-builds#diagnose-slow-builds"
        );
        assert!(search("how to set up bazel remote cache for ci")
            .unwrap()
            .matches[0]
            .id
            .starts_with("guide/infrastructure"));
        assert!(search(&"x".repeat(257)).is_err());
        assert!(search("   ").is_err());
        assert!(search("zznosuchtermzz").unwrap().matches.is_empty());
        assert!(read("../../Cargo.toml").is_err());
    }

    #[test]
    fn parent_heading_previews_its_first_nested_instruction() {
        let hits = search("Cache Dockerfile builds").unwrap();
        assert!(hits.matches[0].excerpt.contains("Dockerfile"));
    }

    #[test]
    fn every_section_id_reads_its_own_heading() {
        for (id, body) in PAGES.iter() {
            let headings = sections(id, body);
            assert!(!headings.is_empty(), "{id}");
            for heading in headings {
                let page = read(&heading.id).unwrap();
                assert!(
                    page.markdown
                        .starts_with(body[heading.start..].lines().next().unwrap()),
                    "{}",
                    heading.id
                );
            }
        }
    }
}
