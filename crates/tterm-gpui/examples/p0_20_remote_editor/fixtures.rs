//! Small language fixtures and a reproducible runtime-only 50 MiB document.

use std::io::Write;
use std::path::PathBuf;

/// The language families listed on the P0-20 task card, plus the TS, TSX and
/// JSX fixtures the remote editor verifies.
pub const LANGUAGES: [&str; 10] = [
    "css",
    "html",
    "javascript",
    "jsx",
    "json",
    "markdown",
    "rust",
    "tsx",
    "typescript",
    "yaml",
];

/// The registered grammar that parses a fixture. JSX shares the JavaScript
/// grammar in the pinned highlighter, matching the production editor's
/// `language_for` mapping for `.jsx` files.
pub fn grammar(language: &str) -> &'static str {
    match language {
        "css" => "css",
        "html" => "html",
        "javascript" | "jsx" => "javascript",
        "json" => "json",
        "markdown" => "markdown",
        "rust" => "rust",
        "tsx" => "tsx",
        "typescript" => "typescript",
        "yaml" => "yaml",
        _ => "text",
    }
}

/// Supplies recognizable syntax and Chinese text without external files.
pub fn sample(language: &str) -> &'static str {
    match language {
        "css" => "/* 中文 */\nbody { color: red; margin: 12px; }\n",
        "html" => "<!-- 中文 -->\n<h1 class=\"title\">Hello</h1>\n",
        "javascript" => "// 中文\nconst hello = (name) => `Hello ${name}`;\n",
        "jsx" => "// 中文\nconst App = () => <div className=\"title\">Hello</div>;\n",
        "json" => "{\"name\": \"中文\", \"enabled\": true, \"count\": 12}\n",
        "markdown" => "# 中文\n**bold** and `code`\n- item\n",
        "rust" => "// 中文\nfn main() { println!(\"Hello\"); }\n",
        "tsx" => "// 中文\nconst App = (name: string) => <div className=\"title\">{name}</div>;\n",
        "typescript" => {
            "// 中文\ninterface Greeting { name: string }\nconst hello = (name: string): string => `Hello ${name}`;\n"
        }
        "yaml" => "# 中文\nname: hello\nenabled: true\nitems:\n  - one\n",
        _ => panic!("unknown language fixture: {language}"),
    }
}

/// Generates a disposable file under the system temporary directory, so a
/// failed run never leaves 50 MiB inside the repository.
pub fn large_file() -> Result<PathBuf, String> {
    let folder = std::env::temp_dir().join("tterm-gpui-dev-P0-20");
    std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    let path = folder.join("50MiB.txt");
    let mut file =
        std::io::BufWriter::new(std::fs::File::create(&path).map_err(|error| error.to_string())?);
    // Exactly 1024 bytes per line, 51,200 lines; no fixture is checked in.
    let line = format!("{}\n", "x".repeat(1023));
    for _ in 0..51_200 {
        file.write_all(line.as_bytes())
            .map_err(|error| error.to_string())?;
    }
    file.flush().map_err(|error| error.to_string())?;
    Ok(path)
}
