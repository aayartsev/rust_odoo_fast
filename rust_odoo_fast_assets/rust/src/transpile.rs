use regex::Regex;
use std::collections::BTreeSet;
use std::sync::OnceLock;

fn re(pattern: &'static str) -> Regex {
    Regex::new(pattern).expect(pattern)
}

fn url_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        re(r"/?(?P<module>\S+)/(?:[\S/]*/)?static/(?P<type>src|tests|lib)(?P<url>/[\S/]*)")
    })
}

fn odoo_module_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        re(r"(?x)\s*/(?:\*|/).*(?m)@odoo-module(?P<ignore>\s+ignore)?(?:\s+alias=(?P<alias>[^\s*]+))?(?:\s+default=(?P<default>[\w$]+))?")
    })
}

pub fn is_odoo_module(url: &str, content: &str) -> bool {
    let result = odoo_module_re().captures(content);
    if let Some(caps) = result.as_ref() {
        if caps.name("ignore").is_some() {
            return false;
        }
    }
    let addon = url.split('/').nth(1).unwrap_or("");
    if url.starts_with(&format!("/{addon}/static/src")) || url.starts_with(&format!("/{addon}/static/tests"))
    {
        return true;
    }
    result.is_some()
}

pub fn transpile_javascript(url: &str, content: &str) -> Result<String, String> {
    let module_path = url_to_module_path(url)?;
    let legacy = get_aliased_odoo_define_content(&module_path, content);
    let mut dependencies = BTreeSet::new();
    let mut content = content.to_string();
    content = convert_legacy_default_import(&content);
    content = convert_basic_import(&content);
    content = convert_default_and_named_import(&content);
    content = convert_default_and_star_import(&content);
    content = convert_default_import(&content);
    content = convert_star_import(&content);
    content = convert_unnamed_relative_import(&content);
    content = convert_from_export(&content);
    content = convert_star_from_export(&content);
    content = remove_index(&content);
    content = convert_relative_require(url, &mut dependencies, &content)?;
    content = convert_export_function(&content);
    content = convert_export_class(&content);
    content = convert_variable_export(&content);
    content = convert_object_export(&content);
    content = convert_default_export(&content);
    content = wrap_with_odoo_define(&module_path, &dependencies, &content);
    content = convert_t(url, &content)?;
    if let Some(legacy) = legacy {
        content.push_str(&legacy);
    }
    Ok(content)
}

fn url_to_module_path(url: &str) -> Result<String, String> {
    let caps = url_re()
        .captures(url)
        .ok_or_else(|| format!("The js file {url:?} must be in the folder '/static/src' or '/static/lib' or '/static/test'"))?;
    let mut path = caps.name("url").unwrap().as_str().to_string();
    if path.ends_with("/index.js") || path.ends_with("/index") {
        if let Some((head, _)) = path.rsplit_once('/') {
            path = head.to_string();
        }
    }
    if path.ends_with(".js") {
        path.truncate(path.len() - 3);
    }
    let module = caps.name("module").unwrap().as_str();
    match caps.name("type").unwrap().as_str() {
        "src" => Ok(format!("@{module}{path}")),
        "lib" => Ok(format!("@{module}/../lib{path}")),
        _ => Ok(format!("@{module}/../tests{path}")),
    }
}

fn wrap_with_odoo_define(module_path: &str, dependencies: &BTreeSet<String>, content: &str) -> String {
    let deps: Vec<String> = dependencies.iter().map(|item| format!("'{item}'")).collect();
    format!(
        "odoo.define({module_path:?}, [{}], function (require) {{\n'use strict';\nlet __exports = {{}};\n{content}\nreturn __exports;\n}});\n",
        deps.join(", ")
    )
}

fn convert_export_function(content: &str) -> String {
    re(r"(?m)^(?P<space>\s*)export\s+(?P<type>(async\s+)?function)\s+(?P<identifier>[\w$]+)")
        .replace_all(content, "${space}__exports.$identifier = $identifier; $type $identifier")
        .into_owned()
}

fn convert_export_class(content: &str) -> String {
    re(r"(?m)^(?P<space>\s*)export\s+(?P<type>class)\s+(?P<identifier>[\w$]+)")
        .replace_all(
            content,
            "${space}const $identifier = __exports.$identifier = $type $identifier",
        )
        .into_owned()
}

fn convert_export_function_default(content: &str) -> String {
    re(r"(?m)^(?P<space>\s*)export\s+default\s+(?P<type>(async\s+)?function)\s+(?P<identifier>[\w$]+)")
        .replace_all(
            content,
            "${space}__exports[Symbol.for(\"default\")] = $identifier; $type $identifier",
        )
        .into_owned()
}

fn convert_export_class_default(content: &str) -> String {
    re(r"(?m)^(?P<space>\s*)export\s+default\s+(?P<type>class)\s+(?P<identifier>[\w$]+)")
        .replace_all(
            content,
            "${space}const $identifier = __exports[Symbol.for(\"default\")] = $type $identifier",
        )
        .into_owned()
}

fn convert_t(url: &str, content: &str) -> Result<String, String> {
    if url.ends_with(".test.js") {
        return Ok(content.to_string());
    }
    let module_name = url_re()
        .captures(url)
        .and_then(|caps| caps.name("module").map(|m| m.as_str().to_string()))
        .ok_or_else(|| format!("cannot detect module for {url}"))?;
    let t_fn = re(r#"(?m)^\s*const\s*\{(?:\s*\w*\s*,)*\s*(appTranslateFn)\s*(?:,\s*\w*\s*)*,?\s*\}\s*=\s*require\("@web/core/l10n/translation"\);$"#);
    let gettext = re(r#"(?m)^(?P<line>\s*const\s*\{(?:\s*\w*\s*,)*\s*_t\s*(?:,\s*\w*\s*)*,?\s*\}\s*=\s*require\("@web/core/l10n/translation"\);)$"#);
    let has_app = t_fn.is_match(content);
    Ok(gettext
        .replace_all(content, |caps: &regex::Captures| {
            let line = caps.name("line").unwrap().as_str();
            let renamed = if has_app {
                line.replace("_t", "__not_defined__")
            } else {
                line.replace("_t", "appTranslateFn")
            };
            format!(
                "{renamed}const _t = (str, ...args) => appTranslateFn(str, \"{module_name}\", ...args);"
            )
        })
        .into_owned())
}

fn convert_variable_export(content: &str) -> String {
    re(r"(?m)^(?P<space>\s*)export\s+(?P<type>let|const|var)\s+(?P<identifier>[\w$]+)")
        .replace_all(content, "${space}$type $identifier = __exports.$identifier")
        .into_owned()
}

fn convert_variable_export_default(content: &str) -> String {
    re(r"(?m)^(?P<space>\s*)export\s+default\s+(?P<type>let|const|var)\s+(?P<identifier>[\w$]+)\s*")
        .replace_all(
            content,
            "${space}$type $identifier = __exports[Symbol.for(\"default\")]",
        )
        .into_owned()
}

fn convert_as(val: &str) -> String {
    let parts: Vec<&str> = val.split(" as ").collect();
    if parts.len() < 2 {
        val.to_string()
    } else {
        format!("{}: {}", parts[1].trim(), parts[0].trim())
    }
}

fn remove_as(val: &str) -> String {
    val.split(" as ").next().unwrap_or(val).trim().to_string()
}

fn convert_object_export(content: &str) -> String {
    re(r"(?m)^(?P<space>\s*)export\s*(?P<object>\{[\w$\s,]+\})")
        .replace_all(content, |caps: &regex::Captures| {
            let object = caps.name("object").unwrap().as_str();
            let inner = &object[1..object.len() - 1];
            let converted = inner
                .split(',')
                .map(convert_as)
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "{}Object.assign(__exports, {{{converted}}})",
                caps.name("space").unwrap().as_str()
            )
        })
        .into_owned()
}

fn convert_from_export(content: &str) -> String {
    re(r#"(?m)^(?P<space>\s*)export\s*(?P<object>\{[\w$\s,]+\})\s*from\s*(?P<path>["'`][^"'`]+["'`])"#)
        .replace_all(content, |caps: &regex::Captures| {
            let object = caps.name("object").unwrap().as_str();
            let inner = &object[1..object.len() - 1];
            let clean = inner.split(',').map(remove_as).collect::<Vec<_>>().join(",");
            let processed = inner.split(',').map(convert_as).collect::<Vec<_>>().join(", ");
            format!(
                "{space}{{const {{{clean}}} = require({path});Object.assign(__exports, {{{processed}}})}}",
                space = caps.name("space").unwrap().as_str(),
                path = caps.name("path").unwrap().as_str(),
            )
        })
        .into_owned()
}

fn convert_star_from_export(content: &str) -> String {
    re(r#"(?m)^(?P<space>\s*)export\s*\*\s*from\s*(?P<path>["'`][^"'`]+["'`])"#)
        .replace_all(content, "${space}Object.assign(__exports, require($path))")
        .into_owned()
}

fn convert_default_export(content: &str) -> String {
    let mut content = convert_export_function_default(content);
    content = convert_export_class_default(&content);
    content = convert_variable_export_default(&content);
    re(r"(?m)^(?P<space>\s*)export\s+default(?:\s+[\w$]+\s*=)?")
        .replace_all(&content, "${space}__exports[Symbol.for(\"default\")] =")
        .into_owned()
}

fn convert_basic_import(content: &str) -> String {
    re(r#"(?m)^(?P<space>\s*)import\s+(?P<object>\{[\s\w$,]+\})\s*from\s*(?P<path>["'`][^"'`]+["'`])"#)
        .replace_all(content, |caps: &regex::Captures| {
            let object = caps.name("object").unwrap().as_str().replace(" as ", ": ");
            format!(
                "{}const {} = require({})",
                caps.name("space").unwrap().as_str(),
                object,
                caps.name("path").unwrap().as_str()
            )
        })
        .into_owned()
}

fn convert_legacy_default_import(content: &str) -> String {
    re(r#"(?m)^(?P<space>\s*)import\s+(?P<identifier>[\w$]+)\s*from\s*(?P<path>["'`][^@\."'`][^"'`]*["'`])"#)
        .replace_all(content, "${space}const $identifier = require($path)")
        .into_owned()
}

fn convert_default_import(content: &str) -> String {
    re(r#"(?m)^(?P<space>\s*)import\s+(?P<identifier>[\w$]+)\s*from\s*(?P<path>["'`][^"'`]+["'`])"#)
        .replace_all(
            content,
            "${space}const $identifier = require($path)[Symbol.for(\"default\")]",
        )
        .into_owned()
}

fn convert_default_and_named_import(content: &str) -> String {
    let legacy = re(r#"["'`][^@\."'`][^"'`]*["'`]"#);
    re(r#"(?m)^(?P<space>\s*)import\s+(?P<default_export>[\w$]+)\s*,\s*(?P<named_exports>\{[\s\w$,]+\})\s*from\s*(?P<path>["'`][^"'`]+["'`])"#)
        .replace_all(content, |caps: &regex::Captures| {
            let space = caps.name("space").unwrap().as_str();
            let default_export = caps.name("default_export").unwrap().as_str();
            let path = caps.name("path").unwrap().as_str();
            let named = caps.name("named_exports").unwrap().as_str().replace(" as ", ": ");
            if legacy.is_match(path) {
                format!("{space}const {default_export} = require({path});\n{space}const {named} = {default_export}")
            } else {
                let named_inner = &named[1..];
                format!("{space}const {{ [Symbol.for(\"default\")]: {default_export},{named_inner} = require({path})")
            }
        })
        .into_owned()
}

fn convert_relative_require(
    url: &str,
    dependencies: &mut BTreeSet<String>,
    content: &str,
) -> Result<String, String> {
    let require_re = re(r#"(?m)^[^/*\n]*require\((?P<quote>["'`])([^"'`]+)["'`]\)"#);
    let mut new_content = content.to_string();
    let captures: Vec<(String, String)> = require_re
        .captures_iter(content)
        .map(|caps| {
            (
                caps.get(1).unwrap().as_str().to_string(),
                caps.get(2).unwrap().as_str().to_string(),
            )
        })
        .collect();
    for (quote, path) in captures {
        let mut module_path = path.clone();
        if path.starts_with('.') && path.contains('/') {
            module_path = relative_path_to_module_path(url, &path)?;
            let pattern = format!("require\\({quote}{}{quote}\\)", regex::escape(&path));
            new_content = Regex::new(&pattern)
                .unwrap()
                .replace_all(&new_content, format!("require(\"{module_path}\")"))
                .into_owned();
        }
        dependencies.insert(module_path);
    }
    Ok(new_content)
}

fn convert_star_import(content: &str) -> String {
    re(r"(?m)^(?P<space>\s*)import\s+\*\s+as\s+(?P<identifier>[\w$]+)\s*from\s*(?P<path>[^;\n]+)")
        .replace_all(content, "${space}const $identifier = require($path)")
        .into_owned()
}

fn convert_default_and_star_import(content: &str) -> String {
    re(r"(?m)^(?P<space>\s*)import\s+(?P<default_export>[\w$]+)\s*,\s*\*\s+as\s+(?P<named_exports_alias>[\w$]+)\s*from\s*(?P<path>[^;\n]+)")
        .replace_all(
            content,
            "${space}const $named_exports_alias = require($path);\n${space}const $default_export = $named_exports_alias[Symbol.for(\"default\")]",
        )
        .into_owned()
}

fn convert_unnamed_relative_import(content: &str) -> String {
    re(r"(?m)^(?P<space>\s*)import\s+(?P<path>[^;\n]+)")
        .replace_all(content, "${space}require($path)")
        .into_owned()
}

fn remove_index(content: &str) -> String {
    re(r#"(?m)require\s*\(\s*(?P<path>["'`][^"'`]*/index/?["'`])\s*\)"#)
        .replace_all(content, |caps: &regex::Captures| {
            let path = caps.name("path").unwrap().as_str();
            let quote = &path[0..1];
            let cut = path.rfind("/index").unwrap_or(path.len() - 1);
            format!("require({}{})", &path[..cut], quote)
        })
        .into_owned()
}

fn relative_path_to_module_path(url: &str, path_rel: &str) -> Result<String, String> {
    let url_split: Vec<&str> = url.split('/').collect();
    let path_rel_split: Vec<&str> = path_rel.split('/').collect();
    let nb_back = path_rel_split.iter().filter(|part| **part == "..").count() + 1;
    let mut result = url_split[..url_split.len().saturating_sub(nb_back)].to_vec();
    result.extend(
        path_rel_split
            .into_iter()
            .filter(|part| *part != ".." && *part != "."),
    );
    url_to_module_path(&result.join("/"))
}

fn get_aliased_odoo_define_content(module_path: &str, content: &str) -> Option<String> {
    let caps = odoo_module_re().captures(content)?;
    let alias = caps.name("alias")?.as_str();
    if caps.name("default").is_some() {
        Some(format!(
            "\nodoo.define(`{alias}`, ['{module_path}'], function (require) {{\n                        return require('{module_path}');\n                        }});\n"
        ))
    } else {
        Some(format!(
            "\nodoo.define(`{alias}`, ['{module_path}'], function (require) {{\n                        return require('{module_path}')[Symbol.for(\"default\")];\n                        }});\n"
        ))
    }
}
