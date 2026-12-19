use crate::protocol::{AssetFile, Request, Response};
use crate::sourcemap::SourceMapGenerator;
use base64::Engine;
use regex::Regex;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn compile_binary(request: &Request) -> Result<Response, String> {
    let extension = request
        .binary_extension
        .clone()
        .ok_or_else(|| "binary_extension is required".to_string())?;
    let file = request
        .files
        .iter()
        .find(|file| file.kind == "binary" && file.extension == extension)
        .ok_or_else(|| format!("binary file .{extension} not found"))?;
    Ok(Response {
        content_b64: Some(file.content_b64.clone()),
        ..Response::default()
    })
}

pub fn compile_css_bundle(request: &Request) -> Result<Response, String> {
    let mut css_errors = Vec::new();
    let stylesheets = prepare_stylesheets(request, &mut css_errors);
    let compiled = preprocess_css(request, &stylesheets, &mut css_errors)?;
    if request.debug_assets {
        compile_css_debug(request, &compiled, css_errors)
    } else {
        let mut matches = Vec::new();
        let import_re = Regex::new(r"(?m)(@import[^;{]+;?)").unwrap();
        let css = import_re
            .replace_all(&compiled, |caps: &regex::Captures| {
                matches.push(caps.get(0).unwrap().as_str().to_string());
                ""
            })
            .into_owned();
        matches.push(css);
        Ok(Response {
            content: Some(matches.join("\n")),
            css_errors,
            ..Response::default()
        })
    }
}

struct PreparedSheet {
    id: String,
    url: String,
    name: String,
    extension: String,
    source: String,
    content: String,
}

fn prepare_stylesheets(request: &Request, css_errors: &mut Vec<String>) -> Vec<PreparedSheet> {
    request
        .files
        .iter()
        .filter(|file| matches!(file.kind.as_str(), "css" | "scss" | "sass" | "less"))
        .enumerate()
        .map(|(index, file)| {
            let raw = raw_css(file, request, css_errors);
            let source = if file.kind == "sass" {
                format!("/*! sheet{index} */\n{}", normalize_sass_indent(&raw))
            } else {
                format!("/*! sheet{index} */\n{raw}")
            };
            PreparedSheet {
                id: format!("sheet{index}"),
                url: file.url.clone(),
                name: if file.name.is_empty() {
                    file.url.clone()
                } else {
                    file.name.clone()
                },
                extension: file.kind.clone(),
                source,
                content: raw,
            }
        })
        .collect()
}

fn raw_css(file: &AssetFile, request: &Request, css_errors: &mut Vec<String>) -> String {
    let mut content = if file.inline.is_empty() {
        file.content.clone()
    } else {
        file.inline.clone()
    };
    if !request.css_urls.is_empty() {
        let url_re = Regex::new(r#"\burl\(['"]?(.*?)['"]?\)"#).unwrap();
        content = url_re
            .replace_all(&content, |caps: &regex::Captures| {
                let plain = caps.get(1).unwrap().as_str().split('?').next().unwrap_or("");
                if let Some(mapped) = request.css_urls.get(plain) {
                    format!("url(\"{}\")", mapped.replace('"', "%22"))
                } else {
                    caps.get(0).unwrap().as_str().to_string()
                }
            })
            .into_owned();
    }
    let web_dir = Path::new(&file.url)
        .parent()
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default();
    // Как в Odoo: относительные @import переписываются только у обычного CSS.
    // У SCSS/SASS/LESS их должен разобрать компилятор по путям поиска.
    if file.kind == "css" {
        let import_re = Regex::new(r#"@import\s+(['"])([^'"]+)"#).unwrap();
        content = import_re
            .replace_all(&content, |caps: &regex::Captures| {
                let quote = caps.get(1).unwrap().as_str();
                let path = caps.get(2).unwrap().as_str();
                if path.starts_with('/') || path.starts_with("http://") || path.starts_with("https://") || path.starts_with('"') {
                    caps.get(0).unwrap().as_str().to_string()
                } else {
                    format!("@import {quote}{web_dir}/{path}")
                }
            })
            .into_owned();
    }
    let rx_url = Regex::new(r#"(?P<prefix>url\s*\(\s*['"]?)(?P<rest>[^'")]+)"#).unwrap();
    content = rx_url
        .replace_all(&content, |caps: &regex::Captures| {
            let rest = caps.name("rest").unwrap().as_str();
            if rest.starts_with('/')
                || rest.starts_with("http://")
                || rest.starts_with("https://")
                || rest.starts_with("data:")
                || rest.starts_with("#{")
            {
                caps.get(0).unwrap().as_str().to_string()
            } else {
                format!("{}{web_dir}/{rest}", caps.name("prefix").unwrap().as_str())
            }
        })
        .into_owned();
    let charset = Regex::new(r#"(@charset "[^"]+";)"#).unwrap();
    content = charset.replace_all(&content, "").into_owned();
    if content.is_empty() && !file.content.is_empty() {
        css_errors.push(format!("Could not get content for {}", file.url));
    }
    content
}

fn preprocess_css(
    request: &Request,
    stylesheets: &[PreparedSheet],
    css_errors: &mut Vec<String>,
) -> Result<String, String> {
    if stylesheets.is_empty() {
        return Ok(String::new());
    }
    let mut compiled = String::new();
    for kind in ["sass", "scss", "less"] {
        let group: Vec<&PreparedSheet> = stylesheets.iter().filter(|sheet| sheet.extension == kind).collect();
        if group.is_empty() {
            continue;
        }
        let source = group
            .iter()
            .map(|sheet| sheet.source.clone())
            .collect::<Vec<_>>()
            .join("\n");
        compiled.push_str(&compile_group(request, kind, &source, css_errors));
    }
    if request.autoprefix {
        compiled = autoprefix_css(&compiled);
    }
    let mut sheets: Vec<PreparedSheet> = stylesheets
        .iter()
        .map(|sheet| PreparedSheet {
            id: sheet.id.clone(),
            url: sheet.url.clone(),
            name: sheet.name.clone(),
            extension: sheet.extension.clone(),
            source: sheet.source.clone(),
            content: sheet.content.clone(),
        })
        .collect();
    if request.rtl {
        let plain = sheets
            .iter()
            .filter(|sheet| !matches!(sheet.extension.as_str(), "sass" | "scss" | "less"))
            .map(|sheet| sheet.source.clone())
            .collect::<Vec<_>>()
            .join("\n");
        compiled.push_str(&plain);
        compiled = run_rtlcss(request, &compiled, css_errors);
    }

    let split_re = Regex::new(r"/\*! (sheet\d+) \*/").unwrap();
    let ids: Vec<String> = split_re
        .captures_iter(&compiled)
        .map(|caps| caps.get(1).unwrap().as_str().to_string())
        .collect();
    if ids.is_empty() && !compiled.trim().is_empty() {
        // Компилятор мог убрать маркеры. Тогда отдаём уже переведённый CSS,
        // а не исходный SCSS, иначе браузер получит нестили.
        if let Some(sheet) = sheets
            .iter_mut()
            .find(|sheet| matches!(sheet.extension.as_str(), "sass" | "scss" | "less"))
        {
            sheet.content = compiled.clone();
        }
        for sheet in sheets.iter_mut() {
            if matches!(sheet.extension.as_str(), "sass" | "scss" | "less") && sheet.content == sheet.source
            {
                sheet.content.clear();
            }
        }
    } else {
        let mut fragments: Vec<String> = split_re.split(&compiled).map(str::to_string).collect();
        if !fragments.is_empty() {
            let at_rules = fragments.remove(0);
            if !at_rules.trim().is_empty() {
                sheets.insert(
                    0,
                    PreparedSheet {
                        id: "at-rules".into(),
                        url: String::new(),
                        name: "<inline asset>".into(),
                        extension: "css".into(),
                        source: at_rules.clone(),
                        content: at_rules,
                    },
                );
            }
        }
        for (id, fragment) in ids.into_iter().zip(fragments.into_iter()) {
            if let Some(sheet) = sheets.iter_mut().find(|sheet| sheet.id == id) {
                sheet.content = fragment;
            }
        }
    }

    let minify = !request.debug_assets;
    let mut parts = Vec::new();
    for sheet in sheets {
        parts.push(if minify {
            minify_css(&sheet)
        } else {
            sheet.content.clone()
        });
    }
    Ok(parts.join("\n"))
}

fn compile_group(request: &Request, kind: &str, source: &str, css_errors: &mut Vec<String>) -> String {
    let sanitized = sanitize_imports(source, css_errors);
    let result = match kind {
        "scss" | "sass" => compile_sass(request, kind, &sanitized),
        "less" => compile_less(&sanitized),
        _ => Ok(sanitized),
    };
    match result {
        Ok(css) => css.trim().to_string(),
        Err(err) => {
            css_errors.push(err);
            String::new()
        }
    }
}

fn sanitize_imports(source: &str, css_errors: &mut Vec<String>) -> String {
    let import_re = Regex::new(r#"(@import\s?['"]([^'"]+)['"](;?))"#).unwrap();
    let mut seen = Vec::new();
    import_re
        .replace_all(source, |caps: &regex::Captures| {
            let full = caps.get(1).unwrap().as_str();
            let reference = caps.get(2).unwrap().as_str();
            if !reference.contains('.')
                && !seen.iter().any(|item| item == full)
                && !reference.starts_with('.')
                && !reference.starts_with('/')
                && !reference.starts_with('~')
            {
                seen.push(full.to_string());
                full.to_string()
            } else if reference.contains('.') || reference.starts_with('.') || reference.starts_with('/')
            {
                let msg = format!(
                    "Local import '{reference}' is forbidden for security reasons. Please remove all @import {{your_file}} imports in your custom files. In Odoo you have to import all files in the assets, and not through the @import statement."
                );
                css_errors.push(msg);
                String::new()
            } else {
                String::new()
            }
        })
        .into_owned()
}

fn relax_libsass_includes(source: &str) -> String {
    // libsass принимает `@include mixin(...)` без `;`. dart-sass и fugo-sass ждут `;`.
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len() + 64);
    let mut i = 0;
    while i < bytes.len() {
        if source.is_char_boundary(i)
            && source[i..].starts_with("@include")
            && (i == 0 || !is_ident_char(bytes[i - 1]))
        {
            let start = i;
            i += "@include".len();
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            while i < bytes.len() && is_ident_char(bytes[i]) {
                i += 1;
            }
            i = skip_ws_and_comments(bytes, i);
            if i < bytes.len() && bytes[i] == b'(' {
                i = skip_balanced(bytes, i, b'(', b')');
            }
            let after = skip_ws_and_comments(bytes, i);
            out.push_str(&source[start..i]);
            if after < bytes.len() && bytes[after] != b';' && bytes[after] != b'{' {
                out.push(';');
            }
            continue;
        }
        let ch = source[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn relax_libsass_selector_commas(source: &str) -> String {
    // libsass принимает хвостовую запятую в :not()/:is()/:where()/:has().
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    let markers: [&[u8]; 4] = [b":not(", b":is(", b":where(", b":has("];
    while i < bytes.len() {
        let mut matched = None;
        if source.is_char_boundary(i) {
            for marker in markers {
                if bytes[i..].starts_with(marker) {
                    matched = Some(marker.len());
                    break;
                }
            }
        }
        if let Some(marker_len) = matched {
            let open = i + marker_len - 1;
            let close = skip_balanced(bytes, open, b'(', b')');
            let inner = &source[i + marker_len..close.saturating_sub(1)];
            let trimmed = inner.trim_end();
            out.push_str(&source[i..i + marker_len]);
            if trimmed.ends_with(',') {
                out.push_str(trimmed.trim_end_matches(',').trim_end());
            } else {
                out.push_str(inner);
            }
            if close > 0 && bytes.get(close - 1) == Some(&b')') {
                out.push(')');
            }
            i = close;
            continue;
        }
        let ch = source[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn is_ident_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'
}

fn skip_ws_and_comments(bytes: &[u8], mut i: usize) -> usize {
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        return i;
    }
}

fn skip_balanced(bytes: &[u8], mut i: usize, open: u8, close: u8) -> usize {
    let mut depth = 0;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' {
                i = (i + 2).min(bytes.len());
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = Some(b);
            i += 1;
            continue;
        }
        if b == open {
            depth += 1;
        } else if b == close {
            depth -= 1;
            i += 1;
            if depth == 0 {
                return i;
            }
            continue;
        }
        i += 1;
    }
    i
}

fn compile_sass(request: &Request, kind: &str, source: &str) -> Result<String, String> {
    let source = if kind == "scss" {
        relax_libsass_selector_commas(&relax_libsass_includes(source))
    } else {
        source.to_string()
    };
    let mut options = fugo_sass::Options::default().style(fugo_sass::OutputStyle::Expanded);
    if !request.bootstrap_path.is_empty() {
        options = options.load_path(&request.bootstrap_path);
    }
    for path in &request.addon_paths {
        options = options.load_path(path);
        if let Some(parent) = Path::new(path).parent() {
            options = options.load_path(parent);
        }
    }
    let syntax = if kind == "sass" {
        fugo_sass::InputSyntax::Sass
    } else {
        fugo_sass::InputSyntax::Scss
    };
    options = options.input_syntax(syntax);
    fugo_sass::from_string(source, &options).map_err(|err| err.to_string())
}

fn compile_less(source: &str) -> Result<String, String> {
    run_command(&["lessc", "-", "--no-js", "--no-color"], source)
}

fn run_rtlcss(request: &Request, source: &str, css_errors: &mut Vec<String>) -> String {
    let config = if request.rtlcss_config.is_empty() {
        String::new()
    } else {
        request.rtlcss_config.clone()
    };
    let args = if config.is_empty() {
        vec!["rtlcss".to_string(), "-".to_string()]
    } else {
        vec![
            "rtlcss".to_string(),
            "-c".to_string(),
            config,
            "-".to_string(),
        ]
    };
    match run_command_owned(&args, source) {
        Ok(css) => css.trim().to_string(),
        Err(err) => {
            css_errors.push(err);
            source.to_string()
        }
    }
}

fn run_command(args: &[&str], input: &str) -> Result<String, String> {
    let owned: Vec<String> = args.iter().map(|item| item.to_string()).collect();
    run_command_owned(&owned, input)
}

fn run_command_owned(args: &[String], input: &str) -> Result<String, String> {
    let mut child = Command::new(&args[0])
        .args(&args[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("Could not execute command {:?}: {err}", args[0]))?;
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(input.as_bytes())
        .map_err(|err| err.to_string())?;
    let output = child.wait_with_output().map_err(|err| err.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn autoprefix_css(source: &str) -> String {
    let mut compiled = source.trim().to_string();
    let replacements = [
        (
            r"[ \t]\b(appearance: (\w+);)",
            "-webkit-appearance: ${2}; -moz-appearance: ${2}; ${1}",
        ),
        (
            r"[ \t]\b(display: ((?:inline-)?)flex((?: ?!important)?);)",
            "display: -webkit-${2}box${3}; display: -webkit-${2}flex${3}; ${1}",
        ),
        (
            r"[ \t]\b(justify-content: flex-(\w+)((?: ?!important)?);)",
            "-webkit-box-pack: ${2}${3}; ${1}",
        ),
        (
            r"[ \t]\b(flex-flow: (\w+ \w+);)",
            "-webkit-flex-flow: ${2}; ${1}",
        ),
        (
            r"[ \t]\b(flex-direction: (column);)",
            "-webkit-box-orient: vertical; -webkit-box-direction: normal; -webkit-flex-direction: ${2}; ${1}",
        ),
        (
            r"[ \t]\b(flex-wrap: (\w+);)",
            "-webkit-flex-wrap: ${2}; ${1}",
        ),
        (
            r"[ \t]\b(flex: ((\d)+ \d+ (?:\d+|auto));)",
            "-webkit-box-flex: ${3}; -webkit-flex: ${2}; ${1}",
        ),
    ];
    for (pattern, repl) in replacements {
        compiled = Regex::new(pattern)
            .unwrap()
            .replace_all(&compiled, repl)
            .into_owned();
    }
    compiled
}

fn minify_css(sheet: &PreparedSheet) -> String {
    let source_map = Regex::new(r"(/\*# sourceMappingURL=.*)").unwrap();
    let comments = Regex::new(r"(?s)/\*.*?\*/").unwrap();
    let spaces = Regex::new(r"\s+").unwrap();
    let braces = Regex::new(r" *([{}]) *").unwrap();
    let mut content = source_map.replace_all(&sheet.content, "").into_owned();
    content = comments.replace_all(&content, "").into_owned();
    content = spaces.replace_all(&content, " ").into_owned();
    content = braces.replace_all(&content, "$1").into_owned();
    format!("\n/* {} */\n{content}", sheet.name)
}

fn compile_css_debug(request: &Request, compiled: &str, css_errors: Vec<String>) -> Result<Response, String> {
    let import_re = Regex::new(r"(?m)(@import[^;{]+;?)").unwrap();
    let mut matches = Vec::new();
    let css = import_re
        .replace_all(compiled, |caps: &regex::Captures| {
            matches.push(caps.get(0).unwrap().as_str().to_string());
            ""
        })
        .into_owned();
    let content_import_rules = matches.join("\n");
    let source_root = {
        let parts: Vec<&str> = request.asset_url.split('/').collect();
        format!("{}/", vec![".."; parts.len().saturating_sub(2)].join("/"))
    };
    let mut generator = SourceMapGenerator::new(Some(source_root));
    let mut content_bundle_list = vec![content_import_rules.clone()];
    let mut content_line_count = content_import_rules.split('\n').count();
    if !css.trim().is_empty() {
        generator.add_source(&request.bundle, &css, content_line_count, 0);
        content_bundle_list.push(css);
        content_line_count += 1;
    }
    let mut content = content_bundle_list.join("\n");
    content.push_str("\n/*# sourceMappingURL=");
    if request.sourcemap_url.is_empty() {
        content.push_str(&request.asset_url.replace(".css", ".css.map"));
    } else {
        content.push_str(&request.sourcemap_url);
    }
    content.push_str(" */");
    Ok(Response {
        content: Some(content),
        map: Some(generator.get_content()),
        css_errors,
        ..Response::default()
    })
}

fn normalize_sass_indent(content: &str) -> String {
    content.to_string()
}

#[allow(dead_code)]
fn addon_file(addon_paths: &[String], relative: &str) -> Option<PathBuf> {
    for root in addon_paths {
        let candidate = Path::new(root).join(relative);
        if candidate.exists() {
            return Some(candidate);
        }
    }
    None
}

#[allow(dead_code)]
fn decode_b64(value: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(value)
        .unwrap_or_default()
}

#[allow(dead_code)]
fn empty_map() -> HashMap<String, String> {
    HashMap::new()
}
