//! Highlight queries for the grammars the editor adds or amends.
//!
//! gpui-component leaves the Swift, C#, GraphQL, Protocol Buffers and CMake
//! highlight queries empty, and its language pack has no grammars for the
//! server configuration formats. These queries stick to node names and
//! captures that the pinned grammars and the built-in themes understand.

/// Nginx directives, arguments, strings and comments.
pub(super) const NGINX: &str = r#"
(comment) @comment
(directive (keyword) @keyword)
(attribute (keyword) @keyword)
(directive (variable) @variable)
[
  (quoted_string_literal)
  (string_literal)
] @string
[
  (numeric_literal)
  (time)
  (size)
] @number
(boolean) @boolean
"#;

/// Containerfile/Dockerfile instructions, image names and key/value pairs.
pub(super) const DOCKERFILE: &str = r#"
(comment) @comment
[
  "FROM" "AS" "RUN" "CMD" "LABEL" "EXPOSE" "ENV" "ADD" "COPY"
  "ENTRYPOINT" "VOLUME" "USER" "WORKDIR" "ARG" "ONBUILD"
  "STOPSIGNAL" "HEALTHCHECK" "SHELL" "MAINTAINER" "CROSS_BUILD"
] @keyword
[
  (double_quoted_string)
  (single_quoted_string)
  (json_string)
] @string
(image_spec (image_name) @type)
(image_spec (image_tag) @string)
(env_pair name: (unquoted_string) @property)
(arg_pair name: (unquoted_string) @property)
(escape_sequence) @string.escape
"#;

/// Dotenv assignments use the properties grammar's key/value split.
pub(super) const DOTENV: &str = r#"
(comment) @comment
(key) @property
(value) @string
(value (escape) @string.escape)
"#;

/// INI sections, keys, values and comments.
pub(super) const INI: &str = r#"
(comment) @comment
(section_name (text) @type)
(setting (setting_name) @property)
(setting (setting_value) @string)
"#;

/// systemd unit files share the INI grammar; keys are directives and values
/// are arguments.
pub(super) const SYSTEMD: &str = r#"
(comment) @comment
(section_name (text) @type)
(setting (setting_name) @property)
(setting (setting_value) @string)
"#;

/// Java-style properties with comments, keys, values and escapes.
pub(super) const PROPERTIES: &str = r#"
(comment) @comment
(key) @property
(value) @string
(value (escape) @string.escape)
"#;

/// OpenSSH client configuration: directives are keys and arguments are values.
pub(super) const SSH_CONFIG: &str = r#"
(comment) @comment
(key) @keyword
(value) @string
"#;

/// Apache configuration: directives are keys and arguments are values.
pub(super) const APACHE: &str = r#"
(comment) @comment
(key) @keyword
(value) @string
"#;

/// Swift declarations, keywords, comments and literals.
pub(super) const SWIFT: &str = r#"
(comment) @comment
[
  "func" "struct" "class" "enum" "protocol" "extension"
  "let" "var" "return" "if" "for" "while" "switch"
  "case" "import" "as" "in"
] @keyword
(else) @keyword
(line_string_literal) @string
[
  (integer_literal)
  (real_literal)
] @number
(boolean_literal) @boolean
(type_identifier) @type
(function_declaration (simple_identifier) @function)
"#;

/// C# declarations, keywords, comments and literals.
pub(super) const CSHARP: &str = r#"
(comment) @comment
(modifier) @keyword
[
  "using" "namespace" "class" "struct" "interface" "enum"
  "return" "if" "else" "for" "foreach" "while" "new"
  "true" "false"
] @keyword
(string_literal) @string
(integer_literal) @number
(boolean_literal) @boolean
(null_literal) @constant
(class_declaration name: (identifier) @type)
(method_declaration name: (identifier) @function)
"#;

/// GraphQL keywords, comments, names and literals.
pub(super) const GRAPHQL: &str = r#"
(comment) @comment
[
  "query" "mutation" "subscription" "fragment" "on" "type"
  "interface" "union" "enum" "input" "scalar" "schema"
  "extend" "implements" "directive" "repeatable"
] @keyword
(string_value) @string
(int_value) @number
(float_value) @number
(boolean_value) @boolean
(name) @variable
"#;

/// Protocol Buffers keywords, declarations, comments and literals.
pub(super) const PROTO: &str = r#"
(comment) @comment
[
  "syntax" "edition" "package" "option" "import" "service" "rpc"
  "returns" "message" "enum" "oneof" "repeated" "optional"
  "required" "reserved" "extend" "extensions" "to" "stream"
  "map" "public" "weak"
] @keyword
(string) @string
[
  (int_lit)
  (float_lit)
] @number
[
  (true)
  (false)
] @boolean
[
  (message_name)
  (enum_name)
  (service_name)
  (rpc_name)
] @type
"#;

/// CMake commands, strings, variables and comments.
pub(super) const CMAKE: &str = r#"
[
  (line_comment)
  (bracket_comment)
] @comment
(normal_command (identifier) @function)
(quoted_argument) @string
(bracket_argument) @string
(variable) @variable
"#;
