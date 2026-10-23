//! Сверка документации с кодом (`cargo test docs_check`): каждый файл кода есть в карте
//! `docs/README.md`, относительные ссылки ведут на существующие файлы, имена в обратных
//! кавычках в документах (кроме `docs/plans/`) встречаются в `src/`, `shaders/` или `Cargo.toml`. Правила — в AGENTS.md.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Имена из документов, которых нет в нашем коде: встроенные функции WGSL, API Metal и
/// `wgpu`, которых мы не вызываем, имена из сторонних движков.
const EXTERNAL: &[&str] = &[
    "textureSampleCompare",
    "drawIndexedPrimitives",
    "MULTI_DRAW_INDIRECT_COUNT",
    "RG11B10UFLOAT_RENDERABLE",
    "Rg11b10Ufloat",
    "select_nth_unstable",
    "skip_serializing_if",
    "EventLoop",
    "mat4",
    "renet",
];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Все файлы каталога рекурсивно, пути относительно корня проекта через `/`.
fn files_under(dir: &str) -> Vec<String> {
    fn walk(path: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(path).expect("каталог читается") {
            let path = entry.expect("запись каталога читается").path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.file_name().is_some_and(|name| name != ".DS_Store") {
                out.push(path);
            }
        }
    }
    let mut paths = Vec::new();
    walk(&root().join(dir), &mut paths);
    let mut files: Vec<String> = paths
        .iter()
        .map(|path| {
            let relative = path.strip_prefix(root()).expect("файл внутри проекта");
            relative.to_string_lossy().replace('\\', "/")
        })
        .collect();
    files.sort();
    files
}

/// Документы, которые проверяются: все `.md` в `docs/` (с `plans/`) и корневые.
fn documents() -> Vec<String> {
    let mut docs: Vec<String> = files_under("docs")
        .into_iter()
        .filter(|path| path.ends_with(".md"))
        .collect();
    docs.extend(["README.md".to_string(), "AGENTS.md".to_string()]);
    docs
}

fn read(path: &str) -> String {
    fs::read_to_string(root().join(path)).unwrap_or_else(|err| panic!("{path}: {err}"))
}

/// Текст без блоков кода ```…```.
fn prose(text: &str) -> String {
    let mut in_fence = false;
    let mut out = String::new();
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if !in_fence {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Цели ссылок вида `](цель)`.
fn link_targets(text: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("](") {
        rest = &rest[start + 2..];
        if let Some(end) = rest.find(')') {
            targets.push(rest[..end].to_string());
            rest = &rest[end..];
        }
    }
    targets
}

/// Содержимое однострочных фрагментов в обратных кавычках.
fn code_spans(text: &str) -> Vec<String> {
    let mut spans = Vec::new();
    for line in text.lines() {
        let parts: Vec<&str> = line.split('`').collect();
        // Нечётные части — внутри кавычек; незакрытая последняя не считается.
        for index in (1..parts.len().saturating_sub(1)).step_by(2) {
            spans.push(parts[index].to_string());
        }
    }
    spans
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':')
}

/// Хеш коммита (`fb0f09b`) — ссылка на сторонний код, не имя.
fn is_commit_hash(text: &str) -> bool {
    (7..=40).contains(&text.len()) && text.chars().all(|c| c.is_ascii_hexdigit())
}

/// Все слова-идентификаторы кода, шейдеров и `Cargo.toml` (крейты и их фичи).
fn code_words() -> HashSet<String> {
    let mut words = HashSet::new();
    let sources = files_under("src").into_iter().chain(files_under("shaders"));
    for path in sources.chain(["Cargo.toml".to_string()]) {
        let text = read(&path);
        for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
            if !word.is_empty() {
                words.insert(word.to_string());
            }
        }
    }
    words
}

#[test]
fn docs_check_every_code_file_is_mapped() {
    let index = read("docs/README.md");
    let map = &index[index.find("## Файл → документ").expect("в docs/README.md есть карта")..];
    let missing: Vec<String> = files_under("src")
        .into_iter()
        .chain(files_under("shaders"))
        .filter(|path| {
            let name = path.rsplit('/').next().unwrap();
            let dir = &path[..path.rfind('/').unwrap()];
            let ext = name.rsplit('.').next().unwrap();
            !(map.contains(path.as_str())
                || map.contains(&format!("`{name}`"))
                || map.contains(&format!(" {name}`"))
                || map.contains(&format!("`{dir}/*`"))
                || map.contains(&format!("`{dir}/*.{ext}`")))
        })
        .collect();
    assert!(
        missing.is_empty(),
        "файлы без строки в «Файл → документ» (docs/README.md): {missing:?}"
    );
}

#[test]
fn docs_check_relative_links_resolve() {
    let mut broken = Vec::new();
    for doc in documents() {
        let dir = Path::new(&doc).parent().unwrap_or(Path::new(""));
        for target in link_targets(&prose(&read(&doc))) {
            if target.contains("://") || target.starts_with('#') || target.starts_with("mailto:") {
                continue;
            }
            let path = target.split('#').next().unwrap();
            if !root().join(dir).join(path).exists() {
                broken.push(format!("{doc} → {target}"));
            }
        }
    }
    assert!(broken.is_empty(), "битые ссылки: {broken:#?}");
}

#[test]
fn docs_check_names_exist_in_code() {
    let words = code_words();
    let mut unknown = Vec::new();
    for doc in documents() {
        if doc.starts_with("docs/plans/") {
            continue;
        }
        let mut seen = HashSet::new();
        for span in code_spans(&prose(&read(&doc))) {
            if !is_identifier(&span) || is_commit_hash(&span) {
                continue;
            }
            for part in span.split(':').filter(|part| part.len() >= 4) {
                if !words.contains(part) && !EXTERNAL.contains(&part) && seen.insert(part.to_string())
                {
                    unknown.push(format!("{doc}: `{span}`"));
                }
            }
        }
    }
    assert!(
        unknown.is_empty(),
        "имена из документов, которых нет в коде (переименованы? внешнее — в EXTERNAL): {unknown:#?}"
    );
}
