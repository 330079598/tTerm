//! Highlight language detection for files opened in the remote editor.
//!
//! Detection is pure: it looks at the file's path or name first and only then
//! at a bounded view of the first line's shebang. It never reads the disk and
//! never executes anything.

/// Languages the editor can highlight, as `(syntax id, display name)` pairs.
///
/// The pairs are sorted by display name and omit the plain-text fallback
/// returned when a file cannot be identified.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("apache", "Apache"),
    ("astro", "Astro"),
    ("bash", "Bash"),
    ("c", "C"),
    ("csharp", "C#"),
    ("cpp", "C++"),
    ("cmake", "CMake"),
    ("css", "CSS"),
    ("diff", "Diff"),
    ("dockerfile", "Dockerfile"),
    ("dotenv", "Dotenv"),
    ("elixir", "Elixir"),
    ("go", "Go"),
    ("graphql", "GraphQL"),
    ("html", "HTML"),
    ("ini", "INI"),
    ("json", "JSON"),
    ("java", "Java"),
    ("javascript", "JavaScript"),
    ("kotlin", "Kotlin"),
    ("lua", "Lua"),
    ("make", "Makefile"),
    ("markdown", "Markdown"),
    ("nginx", "Nginx"),
    ("php", "PHP"),
    ("properties", "Properties"),
    ("proto", "Protocol Buffers"),
    ("python", "Python"),
    ("ruby", "Ruby"),
    ("rust", "Rust"),
    ("sql", "SQL"),
    ("ssh_config", "SSH Config"),
    ("scala", "Scala"),
    ("svelte", "Svelte"),
    ("swift", "Swift"),
    ("toml", "TOML"),
    ("tsx", "TSX"),
    ("typescript", "TypeScript"),
    ("yaml", "YAML"),
    ("zig", "Zig"),
    ("systemd", "systemd"),
];

/// How many bytes of the first line are inspected for a shebang.
const SHEBANG_SCAN_LIMIT: usize = 512;

/// Detects the highlight language for a file.
///
/// `path` may be a full remote path or a simple file name. Known names and
/// suffixes win; when they do not identify the file, `content`'s first line is
/// checked for a shebang, bounded to [`SHEBANG_SCAN_LIMIT`] bytes. The
/// returned id matches an entry in [`LANGUAGES`], or `"text"` when the file is
/// unknown or plain text.
pub fn detect(path: &str, content: &str) -> &'static str {
    detect_from_path(path)
        .or_else(|| detect_from_shebang(content))
        .unwrap_or("text")
}

/// Detects a language from a path or file name without looking at content.
fn detect_from_path(path: &str) -> Option<&'static str> {
    if path.is_empty() {
        return None;
    }
    let lower = path.to_ascii_lowercase().replace('\\', "/");
    let segments: Vec<&str> = lower.split('/').filter(|part| !part.is_empty()).collect();
    let name = *segments.last()?;
    if let Some(language) = from_known_name(name) {
        return Some(language);
    }
    let extension = name.rsplit_once('.').map(|(_, extension)| extension);
    if let Some(language) = extension.and_then(from_extension) {
        return Some(language);
    }
    let parents = &segments[..segments.len() - 1];
    from_config_path(parents, name, extension)
}

/// Matches file names that identify a language regardless of their suffix.
fn from_known_name(name: &str) -> Option<&'static str> {
    match name {
        ".bashrc" | ".bash_profile" | ".bash_login" | ".bash_logout" | ".profile" | ".zshrc"
        | ".zprofile" | ".zshenv" | ".zlogin" | ".zlogout" => Some("bash"),
        "makefile" | "gnumakefile" | "bsdmakefile" => Some("make"),
        "cmakelists.txt" => Some("cmake"),
        "dockerfile" | "containerfile" => Some("dockerfile"),
        ".env" => Some("dotenv"),
        "ssh_config" | "sshd_config" => Some("ssh_config"),
        "nginx.conf" => Some("nginx"),
        "httpd.conf" | "apache2.conf" | ".htaccess" => Some("apache"),
        _ => {
            if name.starts_with(".env.") {
                Some("dotenv")
            } else if name.starts_with("dockerfile.")
                || name.starts_with("containerfile.")
                || name.ends_with(".dockerfile")
                || name.ends_with(".containerfile")
            {
                Some("dockerfile")
            } else {
                None
            }
        }
    }
}

/// Maps a lower-case file suffix to its language.
fn from_extension(extension: &str) -> Option<&'static str> {
    match extension {
        "rs" => Some("rust"),
        "ts" => Some("typescript"),
        "tsx" => Some("tsx"),
        "js" | "jsx" | "mjs" | "cjs" => Some("javascript"),
        "json" | "jsonc" => Some("json"),
        "toml" => Some("toml"),
        "yaml" | "yml" => Some("yaml"),
        "sh" | "bash" | "zsh" | "ksh" => Some("bash"),
        "py" | "pyi" | "pyw" => Some("python"),
        "md" | "markdown" => Some("markdown"),
        "html" | "htm" | "xml" | "xhtml" => Some("html"),
        "css" | "scss" | "sass" | "less" => Some("css"),
        "astro" => Some("astro"),
        "c" | "h" => Some("c"),
        "cc" | "cpp" | "cxx" | "c++" | "hh" | "hpp" | "hxx" | "h++" | "ipp" | "tpp" => Some("cpp"),
        "cs" | "csx" => Some("csharp"),
        "diff" | "patch" => Some("diff"),
        "ex" | "exs" => Some("elixir"),
        "go" => Some("go"),
        "graphql" | "gql" | "graphqls" => Some("graphql"),
        "java" => Some("java"),
        "kt" | "kts" => Some("kotlin"),
        "lua" => Some("lua"),
        "mk" | "make" => Some("make"),
        "cmake" => Some("cmake"),
        "php" | "phtml" | "php3" | "php4" | "php5" | "phps" => Some("php"),
        "proto" => Some("proto"),
        "rb" | "rake" | "gemspec" => Some("ruby"),
        "scala" | "sc" => Some("scala"),
        "sql" => Some("sql"),
        "svelte" => Some("svelte"),
        "swift" => Some("swift"),
        "zig" => Some("zig"),
        "service" | "socket" | "device" | "mount" | "automount" | "swap" | "timer" | "path"
        | "slice" | "scope" | "target" => Some("systemd"),
        "ini" | "cfg" => Some("ini"),
        "properties" => Some("properties"),
        "env" => Some("dotenv"),
        _ => None,
    }
}

/// Matches well-known configuration directories and bundled config names.
fn from_config_path(parents: &[&str], name: &str, extension: Option<&str>) -> Option<&'static str> {
    let in_ssh_dropin = parents
        .iter()
        .any(|part| matches!(*part, "ssh_config.d" | "sshd_config.d"));
    let in_ssh_dir = parents.contains(&".ssh");
    if in_ssh_dropin
        || (in_ssh_dir
            && (name == "config" || parents.contains(&"config.d") || parents.contains(&"conf.d")))
    {
        return Some("ssh_config");
    }

    if parents.contains(&"nginx")
        && (extension == Some("conf")
            || parents.contains(&"sites-available")
            || parents.contains(&"sites-enabled"))
    {
        return Some("nginx");
    }

    if (parents.contains(&"apache2") || parents.contains(&"httpd"))
        && (extension == Some("conf")
            || parents.contains(&"sites-available")
            || parents.contains(&"sites-enabled"))
    {
        return Some("apache");
    }

    None
}

/// Reads a shebang from a bounded prefix of the content's first line.
fn detect_from_shebang(content: &str) -> Option<&'static str> {
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    let body = content.strip_prefix("#!")?;
    let mut scan_end = body.len().min(SHEBANG_SCAN_LIMIT);
    if !body.is_char_boundary(scan_end) {
        scan_end = body.floor_char_boundary(scan_end);
    }
    let prefix = &body[..scan_end];
    let line_end = prefix.find('\n').unwrap_or(prefix.len());
    let raw_line = &prefix[..line_end];
    let truncated = line_end == prefix.len() && scan_end < body.len();
    let mut line = raw_line.trim();
    // A token cut by the scan limit is not a complete interpreter name.
    if truncated
        && !raw_line
            .chars()
            .next_back()
            .is_some_and(char::is_whitespace)
    {
        line = match line.rfind(char::is_whitespace) {
            Some(index) => line[..index].trim_end(),
            None => "",
        };
    }
    let mut tokens = line.split_whitespace();
    let first = tokens.next()?;
    let interpreter = if basename(first).eq_ignore_ascii_case("env") {
        env_interpreter(tokens)?
    } else {
        first
    };
    language_for_interpreter(basename(interpreter))
}

/// Skips `env` options and assignments to find the interpreter it runs.
fn env_interpreter<'a>(mut tokens: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    while let Some(token) = tokens.next() {
        if token == "--" {
            return tokens.find(|candidate| !is_env_assignment(candidate));
        }
        if let Some(value) = token.strip_prefix("--split-string=") {
            if !value.is_empty() {
                return Some(value);
            }
            continue;
        }
        if token.starts_with('-') {
            if matches!(token, "-u" | "--unset" | "-C" | "--chdir") {
                tokens.next()?;
            }
            continue;
        }
        if is_env_assignment(token) {
            continue;
        }
        return Some(token);
    }
    None
}

/// Reports whether a token is an `env` assignment such as `FOO=bar`.
fn is_env_assignment(token: &str) -> bool {
    let Some((name, _)) = token.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

/// Returns the last path component of a shebang interpreter token.
fn basename(token: &str) -> &str {
    token.rsplit(['/', '\\']).next().unwrap_or(token)
}

/// Maps an interpreter name, with optional numeric version, to a language.
fn language_for_interpreter(program: &str) -> Option<&'static str> {
    let lower = program.to_ascii_lowercase();
    match lower.as_str() {
        "sh" | "bash" | "zsh" | "dash" | "ksh" | "ash" => Some("bash"),
        "python" | "pypy" | "pypy3" => Some("python"),
        "ruby" => Some("ruby"),
        "php" => Some("php"),
        "node" | "nodejs" => Some("javascript"),
        "lua" => Some("lua"),
        "elixir" => Some("elixir"),
        "swift" => Some("swift"),
        "rust-script" => Some("rust"),
        _ => {
            if versioned(&lower, "python") || versioned(&lower, "pypy") {
                Some("python")
            } else if versioned(&lower, "ruby") {
                Some("ruby")
            } else if versioned(&lower, "php") {
                Some("php")
            } else if versioned(&lower, "node") {
                Some("javascript")
            } else if versioned(&lower, "lua") {
                Some("lua")
            } else {
                None
            }
        }
    }
}

/// Reports whether `program` is `stem` followed only by version-like characters.
fn versioned(program: &str, stem: &str) -> bool {
    let Some(rest) = program.strip_prefix(stem) else {
        return false;
    };
    !rest.is_empty()
        && rest
            .chars()
            .all(|character| character.is_ascii_digit() || character == '.')
}

#[cfg(test)]
mod tests;
