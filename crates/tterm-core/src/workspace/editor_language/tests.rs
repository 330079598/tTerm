use std::collections::HashSet;

use super::{LANGUAGES, detect};

const EXPECTED_IDS: &[&str] = &[
    "apache",
    "astro",
    "bash",
    "c",
    "cmake",
    "cpp",
    "csharp",
    "css",
    "diff",
    "dockerfile",
    "dotenv",
    "elixir",
    "go",
    "graphql",
    "html",
    "ini",
    "java",
    "javascript",
    "json",
    "kotlin",
    "lua",
    "make",
    "markdown",
    "nginx",
    "php",
    "properties",
    "proto",
    "python",
    "ruby",
    "rust",
    "scala",
    "sql",
    "ssh_config",
    "svelte",
    "swift",
    "systemd",
    "toml",
    "tsx",
    "typescript",
    "yaml",
    "zig",
];

fn assert_detect(path: &str, content: &str, expected: &str) {
    assert_eq!(
        detect(path, content),
        expected,
        "path={path:?}, content={content:?}"
    );
}

#[test]
fn languages_are_sorted_unique_and_cover_the_exact_ids() {
    let mut names: Vec<&str> = LANGUAGES.iter().map(|(_, name)| *name).collect();
    let sorted = {
        let mut copy = names.clone();
        copy.sort_unstable();
        copy
    };
    assert_eq!(names, sorted);
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), LANGUAGES.len());

    let mut ids = HashSet::new();
    for (id, name) in LANGUAGES {
        assert!(ids.insert(*id), "duplicate id {id}");
        assert!(!id.is_empty());
        assert!(!name.is_empty());
        assert_ne!(*id, "text");
        assert_ne!(*id, "auto");
    }
    let expected: HashSet<&str> = EXPECTED_IDS.iter().copied().collect();
    assert_eq!(ids, expected);
}

#[test]
fn every_listed_language_has_a_representative_path() {
    let cases = [
        ("/etc/apache2/apache2.conf", "apache"),
        ("src/pages/index.astro", "astro"),
        ("scripts/deploy.sh", "bash"),
        ("src/main.c", "c"),
        ("CMakeLists.txt", "cmake"),
        ("include/widget.hpp", "cpp"),
        ("Program.cs", "csharp"),
        ("styles/site.css", "css"),
        ("changes.patch", "diff"),
        ("Dockerfile.dev", "dockerfile"),
        (".env.local", "dotenv"),
        ("lib/app.ex", "elixir"),
        ("cmd/main.go", "go"),
        ("schema.graphql", "graphql"),
        ("index.html", "html"),
        ("settings.ini", "ini"),
        ("Main.java", "java"),
        ("app.jsx", "javascript"),
        ("package.json", "json"),
        ("Main.kt", "kotlin"),
        ("init.lua", "lua"),
        ("GNUmakefile", "make"),
        ("README.md", "markdown"),
        ("/etc/nginx/sites-available/default", "nginx"),
        ("index.php", "php"),
        ("application.properties", "properties"),
        ("schema.proto", "proto"),
        ("tool.pyi", "python"),
        ("app.rb", "ruby"),
        ("main.rs", "rust"),
        ("Main.scala", "scala"),
        ("schema.sql", "sql"),
        ("/etc/ssh/sshd_config.d/50-cloud-init.conf", "ssh_config"),
        ("App.svelte", "svelte"),
        ("Main.swift", "swift"),
        ("/etc/systemd/system/app.service", "systemd"),
        ("Cargo.toml", "toml"),
        ("App.tsx", "tsx"),
        ("app.ts", "typescript"),
        ("compose.yml", "yaml"),
        ("main.zig", "zig"),
    ];
    for (path, expected) in cases {
        assert_detect(path, "", expected);
    }
    let covered: HashSet<&str> = cases.iter().map(|(_, id)| *id).collect();
    let listed: HashSet<&str> = LANGUAGES.iter().map(|(id, _)| *id).collect();
    assert_eq!(covered, listed);
}

#[test]
fn existing_suffix_mappings_are_preserved() {
    let cases = [
        ("main.rs", "rust"),
        ("app.ts", "typescript"),
        ("App.TSX", "tsx"),
        ("index.jsx", "javascript"),
        ("package.json", "json"),
        ("tsconfig.jsonc", "json"),
        ("Cargo.toml", "toml"),
        ("compose.yml", "yaml"),
        ("config.yaml", "yaml"),
        ("deploy.zsh", "bash"),
        ("README.md", "markdown"),
        ("README.markdown", "markdown"),
        ("tool.py", "python"),
        ("module.mjs", "javascript"),
        ("legacy.cjs", "javascript"),
        ("layout.html", "html"),
        ("view.htm", "html"),
        ("page.xml", "html"),
        ("site.css", "css"),
        ("theme.scss", "css"),
        ("theme.sass", "css"),
        ("theme.less", "css"),
    ];
    for (path, expected) in cases {
        assert_detect(path, "", expected);
    }
}

#[test]
fn common_aliases_and_names_are_recognized() {
    let cases = [
        ("run.sh", "bash"),
        ("run.bash", "bash"),
        ("run.zsh", "bash"),
        (".bashrc", "bash"),
        (".profile", "bash"),
        (".zshrc", "bash"),
        (".bash_profile", "bash"),
        ("/home/me/.zprofile", "bash"),
        ("script.pyi", "python"),
        ("changes.diff", "diff"),
        ("changes.patch", "diff"),
        ("Makefile", "make"),
        ("GNUmakefile", "make"),
        ("rules.mk", "make"),
        ("CMakeLists.txt", "cmake"),
        ("helpers.cmake", "cmake"),
        ("schema.gql", "graphql"),
        ("schema.graphql", "graphql"),
        ("lib/app.ex", "elixir"),
        ("test/app_test.exs", "elixir"),
        ("include/header.h", "c"),
        ("include/widget.hpp", "cpp"),
        ("src/main.cpp", "cpp"),
        ("src/main.cc", "cpp"),
        ("src/main.cxx", "cpp"),
        ("View.kt", "kotlin"),
        ("View.kts", "kotlin"),
        ("page.phtml", "php"),
        ("Gemfile", "text"),
        ("init.rb", "ruby"),
        ("build.zig", "zig"),
        ("App.svelte", "svelte"),
        ("styles.xhtml", "html"),
    ];
    for (path, expected) in cases {
        assert_detect(path, "", expected);
    }
}

#[test]
fn suffixes_and_names_ignore_ascii_case() {
    let cases = [
        ("main.RS", "rust"),
        ("package.JSON", "json"),
        ("compose.YML", "yaml"),
        ("config.YAML", "yaml"),
        ("README.MD", "markdown"),
        ("index.HTML", "html"),
        ("site.CSS", "css"),
        ("theme.SCSS", "css"),
        ("theme.LESS", "css"),
        ("app.TS", "typescript"),
        ("App.TsX", "tsx"),
        ("index.JSX", "javascript"),
        ("MAKEFILE", "make"),
        ("CMakeLists.TXT", "cmake"),
        ("DOCKERFILE", "dockerfile"),
        ("APP.DOCKERFILE", "dockerfile"),
        ("DOCKERFILE.DEV", "dockerfile"),
        ("/ETC/NGINX/NGINX.CONF", "nginx"),
        (".ENV.LOCAL", "dotenv"),
        ("/ETC/SSH/SSHD_CONFIG", "ssh_config"),
        ("/HOME/ME/.SSH/CONFIG", "ssh_config"),
    ];
    for (path, expected) in cases {
        assert_detect(path, "", expected);
    }
}

#[test]
fn special_configuration_paths_are_classified_narrowly() {
    let cases = [
        ("/etc/nginx/nginx.conf", "nginx"),
        ("nginx.conf", "nginx"),
        ("/etc/nginx/conf.d/example.conf", "nginx"),
        ("/etc/nginx/sites-available/site", "nginx"),
        ("/etc/nginx/sites-available/site.conf", "nginx"),
        ("/etc/nginx/sites-enabled/default", "nginx"),
        ("Dockerfile", "dockerfile"),
        ("Containerfile", "dockerfile"),
        ("Dockerfile.dev", "dockerfile"),
        ("build/app.dockerfile", "dockerfile"),
        (".env", "dotenv"),
        (".env.production", "dotenv"),
        ("prod.env", "dotenv"),
        ("settings.ini", "ini"),
        ("settings.cfg", "ini"),
        ("/etc/systemd/system/app.service", "systemd"),
        ("/etc/systemd/system/app.timer", "systemd"),
        ("app.socket", "systemd"),
        ("app.mount", "systemd"),
        ("app.target", "systemd"),
        ("ssh_config", "ssh_config"),
        ("/etc/ssh/sshd_config", "ssh_config"),
        ("~/.ssh/config", "ssh_config"),
        ("/home/me/.ssh/config", "ssh_config"),
        ("/etc/ssh/ssh_config.d/50-cloud-init.conf", "ssh_config"),
        ("/etc/ssh/sshd_config.d/10-default.conf", "ssh_config"),
        ("/home/me/.ssh/config.d/work", "ssh_config"),
        ("C:\\Users\\me\\.ssh\\config", "ssh_config"),
        ("application.properties", "properties"),
        (".htaccess", "apache"),
        ("/var/www/site/.htaccess", "apache"),
        ("/etc/httpd/httpd.conf", "apache"),
        ("/etc/apache2/apache2.conf", "apache"),
        ("/etc/apache2/ports.conf", "apache"),
        ("/etc/apache2/sites-available/000-default.conf", "apache"),
        ("/etc/apache2/sites-enabled/000-default", "apache"),
        ("/etc/httpd/conf.d/ssl.conf", "apache"),
    ];
    for (path, expected) in cases {
        assert_detect(path, "", expected);
    }
}

#[test]
fn generic_conf_and_config_names_are_not_misclassified() {
    let cases = [
        ("config", "text"),
        ("config.txt", "text"),
        ("/home/me/config", "text"),
        ("/etc/app/app.conf", "text"),
        ("settings.conf", "text"),
        ("/etc/nginx/mime.types", "text"),
        ("/etc/ssh/ssh_host_rsa_key", "text"),
        ("/etc/ssh/ssh_host_rsa_key.pub", "text"),
        ("/etc/apache2/envvars", "text"),
        ("/etc/systemd/system/README", "text"),
    ];
    for (path, expected) in cases {
        assert_detect(path, "", expected);
    }
    assert_detect("/etc/app/app.conf", "#!/bin/bash\n", "bash");
}

#[test]
fn known_names_and_suffixes_take_priority_over_path_heuristics_and_shebang() {
    assert_detect("config.yaml", "#!/bin/bash\n", "yaml");
    assert_detect("/etc/nginx/conf.d/config.json", "", "json");
    assert_detect("/etc/apache2/sites-available/app.yaml", "", "yaml");
    assert_detect("Makefile", "#!/usr/bin/env python3\n", "make");
    assert_detect("app.tsx", "#!/bin/bash\n", "tsx");
    assert_detect(
        "/etc/ssh/ssh_config.d/app.conf",
        "#!/bin/sh\n",
        "ssh_config",
    );
    assert_detect("notes.txt", "#!/bin/bash\n", "bash");
}

#[test]
fn shebangs_are_read_from_a_bounded_first_line() {
    let cases = [
        ("#!/bin/bash\n", "bash"),
        ("#!/bin/sh -e\n", "bash"),
        ("#! /usr/bin/env bash\n", "bash"),
        ("#!/usr/bin/env python3\n", "python"),
        ("#!/usr/bin/env python3.11\n", "python"),
        ("#!/usr/bin/python3.11\n", "python"),
        ("#!/usr/bin/env -S python3 -u\n", "python"),
        ("#!/usr/bin/env -i FOO=bar python3.12 -O\n", "python"),
        ("#!/usr/bin/env --unset FOO python3\n", "python"),
        ("#!/usr/bin/env -u FOO python3\n", "python"),
        ("#!/usr/bin/env -- python3\n", "python"),
        ("#!/usr/bin/env -S FOO=bar -- python3 -u\n", "python"),
        ("#!/usr/bin/env --split-string=python3 -u\n", "python"),
        ("#!/usr/bin/env pypy3\n", "python"),
        ("#!/usr/bin/env ruby3.2\n", "ruby"),
        ("#!/usr/bin/env php8.2\n", "php"),
        ("#!/usr/bin/env node\n", "javascript"),
        ("#!/usr/bin/env lua5.4\n", "lua"),
        ("#!/usr/bin/env elixir\n", "elixir"),
        ("#!/usr/bin/env swift\n", "swift"),
        ("#!/usr/bin/env rust-script\n", "rust"),
        ("#!/usr/bin/env pythonistas\n", "text"),
        ("#!/usr/bin/env python3-config\n", "text"),
        ("#!/usr/bin/env perl\n", "text"),
        ("#!/usr/bin/env node_modules\n", "text"),
        ("#!/bin/zsh\r\n", "bash"),
        ("\u{feff}#!/usr/bin/env python3\r\n", "python"),
        ("#!/bin/bash\n#!/usr/bin/env python3\n", "bash"),
        ("#!/usr/bin/env\nexec python3\n", "text"),
        ("#!/\n", "text"),
        ("", "text"),
    ];
    for (content, expected) in cases {
        assert_detect("script", content, expected);
    }
}

#[test]
fn shebang_scan_boundary_does_not_match_truncated_tokens() {
    // The scan covers 512 bytes after `#!`; a token whose name is cut exactly
    // after `python3` must not be treated as a complete interpreter.
    let prefix = "#!/usr/bin/env ";
    let filler = 512 - (prefix.len() - 2) - "/python3".len();
    let mut truncated = format!("{prefix}{}/python3", "a".repeat(filler));
    truncated.push_str("not-a-version\n");
    assert_detect("script", &truncated, "text");

    // A complete interpreter before the cut still wins over the truncated token.
    let with_trailing_arg = format!("#!/usr/bin/env python3 {}", "x".repeat(600));
    assert_detect("script", &with_trailing_arg, "python");

    // Truncation inside a multi-byte character must respect char boundaries.
    let unicode_tail = format!("#!/usr/bin/env python3 {}", "é".repeat(600));
    assert_detect("script", &unicode_tail, "python");
}

#[test]
fn long_and_empty_inputs_are_handled_safely() {
    assert_detect("", "", "text");
    assert_detect("", "#!/bin/bash\n", "bash");
    assert_detect("/", "", "text");
    assert_detect("notes.txt", &"x".repeat(200_000), "text");

    let late_shebang = format!("{}\n#!/bin/bash", "x".repeat(100_000));
    assert_detect("script", &late_shebang, "text");

    let long_shebang = format!("#!/usr/bin/env python3{}", " ".repeat(100_000));
    assert_detect("script", &long_shebang, "python");

    let long_prefix = format!("#!{}\n", " ".repeat(100_000));
    assert_detect("script", &long_prefix, "text");

    let many_lines = format!("first line\n{}", "#!/bin/bash\n".repeat(1_000));
    assert_detect("script", &many_lines, "text");
}

#[test]
fn unknown_files_fall_back_to_text() {
    let cases = [
        "notes.txt",
        "README",
        "archive.tar.gz",
        "file.perl",
        "data.csv",
        "binary",
        ".unknown",
    ];
    for path in cases {
        assert_detect(path, "", "text");
    }
}
