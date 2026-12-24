use std::collections::HashSet;

use gpui_kit::component::highlighter::{HighlightTheme, LanguageRegistry, SyntaxHighlighter};
use gpui_kit::component::input::Rope;
use gpui_kit::{HighlightStyle, Hsla};
use tterm_core::workspace::editor_language::LANGUAGES;

use super::ensure_registered;

struct Sample {
    id: &'static str,
    text: &'static str,
    expected: &'static [(&'static str, &'static str)],
}

const SAMPLES: &[Sample] = &[
    Sample {
        id: "apache",
        text: "# Apache\nServerName example.com\nListen 80\n",
        expected: &[("ServerName", "keyword"), ("example.com", "string")],
    },
    Sample {
        id: "astro",
        text: "---\nconst title = \"Hello\";\n---\n<h1 class=\"title\">{title}</h1>\n",
        expected: &[("h1", "tag"), ("class", "property")],
    },
    Sample {
        id: "bash",
        text: "# Bash\nname=\"world\"\necho \"Hello $name\"\n",
        expected: &[("echo", "function")],
    },
    Sample {
        id: "c",
        text: "// 中文\n#include <stdio.h>\nint main(void) { return 0; }\n",
        expected: &[("return", "keyword")],
    },
    Sample {
        id: "cmake",
        text: "# CMake\ncmake_minimum_required(VERSION 3.20)\nproject(remote_editor)\nset(SOURCES \"main.cpp\")\n",
        expected: &[("project", "function"), ("main.cpp", "string")],
    },
    Sample {
        id: "cpp",
        text: "// C++\nclass Greeter {\npublic:\n    int value = 1;\n};\n",
        expected: &[("class", "keyword"), ("public", "keyword")],
    },
    Sample {
        id: "csharp",
        text: "// C#\nusing System;\npublic class Greeter {\n    public string Name = \"Hello\";\n    public int Count() { return 42; }\n}\n",
        expected: &[("class", "keyword"), ("Hello", "string"), ("42", "number")],
    },
    Sample {
        id: "css",
        text: "/* 中文 */\nbody { color: red; margin: 12px; }\n",
        expected: &[("color", "property")],
    },
    Sample {
        id: "diff",
        text: "--- a/old.txt\n+++ b/new.txt\n@@ -1 +1 @@\n-old\n+new\n",
        expected: &[("@@", "attribute")],
    },
    Sample {
        id: "dockerfile",
        text: "# Dockerfile\nFROM alpine:3.20\nRUN echo ok\nENV APP_ENV=production\n",
        expected: &[("FROM", "keyword"), ("APP_ENV", "property")],
    },
    Sample {
        id: "dotenv",
        text: "# Dotenv\nAPP_NAME=remote-editor\nDEBUG=true\nPORT=8080\n",
        expected: &[("APP_NAME", "property"), ("remote-editor", "string")],
    },
    Sample {
        id: "elixir",
        text: "# Elixir\ndefmodule Greeter do\n  def hello do\n    \"Hello\"\n  end\nend\n",
        expected: &[("do", "keyword"), ("Hello", "string")],
    },
    Sample {
        id: "go",
        text: "// Go\npackage main\n\nimport \"fmt\"\n\nfunc main() {\n\tfmt.Println(\"Hello\")\n}\n",
        expected: &[("func", "keyword"), ("package", "keyword")],
    },
    Sample {
        id: "graphql",
        text: "# GraphQL\nquery GetUser {\n  user(name: \"Alice\") {\n    name\n  }\n}\n",
        expected: &[("query", "keyword"), ("Alice", "string")],
    },
    Sample {
        id: "html",
        text: "<!-- 中文 -->\n<h1 class=\"title\">Hello</h1>\n",
        expected: &[("h1", "tag")],
    },
    Sample {
        id: "ini",
        text: "# 配置\n[server]\nport = 8080\nname = remote-editor\n",
        expected: &[("server", "type"), ("port", "property"), ("8080", "string")],
    },
    Sample {
        id: "java",
        text: "// Java\npublic class Greeter {\n    public static void main(String[] args) {\n        System.out.println(\"Hello\");\n    }\n}\n",
        expected: &[
            ("class", "keyword"),
            ("public", "keyword"),
            ("Hello", "string"),
        ],
    },
    Sample {
        id: "javascript",
        text: "// 中文\nconst hello = (name) => `Hello ${name}`;\n",
        expected: &[("const", "keyword")],
    },
    Sample {
        id: "json",
        text: "{\"name\": \"中文\", \"enabled\": true, \"count\": 12}\n",
        expected: &[("\"中文\"", "string"), ("true", "boolean")],
    },
    Sample {
        id: "kotlin",
        text: "// Kotlin\nfun greet(name: String): String {\n    return \"Hello $name\"\n}\n",
        expected: &[("fun", "keyword")],
    },
    Sample {
        id: "lua",
        text: "-- Lua\nlocal function greet(name)\n  return \"Hello \" .. name\nend\n",
        expected: &[("local", "keyword"), ("return", "keyword")],
    },
    Sample {
        id: "make",
        text: "# Makefile\nCC := gcc\nall:\n\t$(CC) -o app main.o\n",
        expected: &[("all", "constant")],
    },
    Sample {
        id: "markdown",
        text: "# 中文\n**bold** and `code`\n- item\n",
        expected: &[("`code`", "text.code.span")],
    },
    Sample {
        id: "nginx",
        text: "# nginx\nworker_processes auto;\nevents {\n    worker_connections 2048;\n}\n",
        expected: &[("worker_processes", "keyword"), ("2048", "number")],
    },
    Sample {
        id: "php",
        text: "<?php\n// PHP\nfunction greet($name) {\n    return \"Hello \" . $name;\n}\n",
        expected: &[("function", "keyword"), ("return", "keyword")],
    },
    Sample {
        id: "properties",
        text: "# Properties\napp.name=remote-editor\napp.port=8080\n",
        expected: &[("app.name", "property"), ("remote-editor", "string")],
    },
    Sample {
        id: "proto",
        text: "// Proto\nsyntax = \"proto3\";\npackage demo;\nmessage User {\n  string name = 1;\n}\n",
        expected: &[("message", "keyword"), ("User", "type")],
    },
    Sample {
        id: "python",
        text: "# Python\ndef greet(name):\n    return \"Hello \" + name\n",
        expected: &[("def", "keyword"), ("return", "keyword")],
    },
    Sample {
        id: "ruby",
        text: "# Ruby\nclass Greeter\n  def greet(name)\n    \"Hello\" + name\n  end\nend\n",
        expected: &[("class", "keyword"), ("def", "keyword")],
    },
    Sample {
        id: "rust",
        text: "// 中文\nfn main() { println!(\"Hello\"); }\n",
        expected: &[("fn", "keyword")],
    },
    Sample {
        id: "scala",
        text: "// Scala\nobject Main {\n  def main(args: Array[String]): Unit = {\n    println(\"Hello\")\n  }\n}\n",
        expected: &[("def", "keyword.function")],
    },
    Sample {
        id: "sql",
        text: "-- SQL 中文\nSELECT name FROM users WHERE id = 42;\n",
        expected: &[("SELECT", "keyword"), ("42", "string")],
    },
    Sample {
        id: "ssh_config",
        text: "# SSH config\nHost example.com\n    HostName example.com\n    User dev\n    Port 22\n",
        expected: &[("HostName", "keyword"), ("22", "string")],
    },
    Sample {
        id: "svelte",
        text: "<!-- Svelte -->\n<h1 class=\"title\">Hello</h1>\n",
        expected: &[("h1", "tag"), ("class", "attribute")],
    },
    Sample {
        id: "swift",
        text: "// Swift\nclass Greeter {\n    func greet() -> String {\n        return \"Hello\"\n    }\n}\n",
        expected: &[("func", "keyword"), ("Hello", "string")],
    },
    Sample {
        id: "systemd",
        text: "[Unit]\nDescription=Remote Editor Service\nAfter=network.target\n\n[Service]\nExecStart=/usr/local/bin/editor --port 8080\nRestart=on-failure\n",
        expected: &[
            ("Unit", "type"),
            ("Description", "property"),
            ("ExecStart", "property"),
        ],
    },
    Sample {
        id: "toml",
        text: "# TOML\ntitle = \"Remote Editor\"\n[server]\nport = 8080\n",
        expected: &[("Remote Editor", "string"), ("8080", "number")],
    },
    Sample {
        id: "tsx",
        text: "// 中文\nconst App = (name: string) => <div className=\"title\">{name}</div>;\n",
        expected: &[("string", "type")],
    },
    Sample {
        id: "typescript",
        text: "// 中文\ninterface Greeting { name: string }\nconst hello = (name: string): string => `Hello ${name}`;\n",
        expected: &[("interface", "keyword")],
    },
    Sample {
        id: "yaml",
        text: "# 中文\nname: hello\nenabled: true\nitems:\n  - one\n",
        expected: &[("# 中文", "comment"), ("true", "boolean")],
    },
    Sample {
        id: "zig",
        text: "// Zig\nconst std = @import(\"std\");\npub fn main() void {\n    const answer: i32 = 42;\n}\n",
        expected: &[("pub", "keyword.modifier"), ("42", "number")],
    },
];

fn style_color_for_token(
    styles: &[(std::ops::Range<usize>, HighlightStyle)],
    text: &str,
    token: &str,
) -> Option<Hsla> {
    let start = text.find(token).expect("the token is in the fixture");
    let end = start + token.len();
    styles.iter().rev().find_map(|(range, style)| {
        (range.start <= start && range.end >= end)
            .then_some(style.color)
            .flatten()
    })
}

#[test]
fn registration_is_idempotent_and_every_listed_id_has_a_grammar() {
    ensure_registered();
    ensure_registered();
    let registry = LanguageRegistry::singleton();
    for &(id, _) in LANGUAGES {
        let config = registry
            .language(id)
            .unwrap_or_else(|| panic!("{id} is registered"));
        assert!(config.has_grammar(), "{id} has a grammar");
        assert!(!config.highlights.is_empty(), "{id} has highlights");
        let highlighter = SyntaxHighlighter::new(id);
        assert_eq!(
            highlighter.language().as_ref(),
            id,
            "{id} builds a highlighter instead of falling back to plain text"
        );
    }
    assert!(registry.language("text").is_some());
    assert!(registry.language("no-such-language").is_none());
}

#[test]
fn every_listed_language_highlights_with_real_styles() {
    ensure_registered();
    let theme = HighlightTheme::default_light();
    let listed: HashSet<&str> = LANGUAGES.iter().map(|(id, _)| *id).collect();
    let tested: HashSet<&str> = SAMPLES.iter().map(|sample| sample.id).collect();
    assert_eq!(tested.len(), SAMPLES.len(), "sample ids are unique");
    assert_eq!(tested, listed, "every listed language has a sample");

    for sample in SAMPLES {
        let rope = Rope::from(sample.text);
        let mut highlighter = SyntaxHighlighter::new(sample.id);
        assert!(
            highlighter.update(None, &rope, None),
            "{} parses",
            sample.id
        );
        assert_eq!(
            highlighter.language().as_ref(),
            sample.id,
            "{} uses its registered grammar",
            sample.id
        );
        let tree = highlighter
            .tree()
            .unwrap_or_else(|| panic!("{} has a syntax tree", sample.id));
        assert!(
            !tree.root_node().has_error(),
            "{} fixture parses without errors: {}",
            sample.id,
            tree.root_node().to_sexp()
        );
        let styles = highlighter.styles(&(0..sample.text.len()), theme.as_ref());
        for &(token, capture) in sample.expected {
            let expected_color = theme
                .style(capture)
                .and_then(|style| style.color)
                .unwrap_or_else(|| panic!("{capture} is in the built-in theme"));
            assert_eq!(
                style_color_for_token(&styles, sample.text, token),
                Some(expected_color),
                "{}: {token:?} should use the built-in {capture} color",
                sample.id
            );
        }
    }
}

#[test]
fn plain_text_and_unknown_languages_stay_unhighlighted() {
    ensure_registered();
    let theme = HighlightTheme::default_light();
    let text = "fn main() { let value = 1; }\n";
    let rope = Rope::from(text);
    for language in ["text", "", "no-such-language"] {
        let mut highlighter = SyntaxHighlighter::new(language);
        assert!(highlighter.update(None, &rope, None));
        assert!(
            highlighter.tree().is_none(),
            "{language:?} must not parse as a source language"
        );
        let styles = highlighter.styles(&(0..text.len()), theme.as_ref());
        assert_eq!(
            styles,
            vec![(0..text.len(), HighlightStyle::default())],
            "{language:?} stays plain"
        );
    }
}
