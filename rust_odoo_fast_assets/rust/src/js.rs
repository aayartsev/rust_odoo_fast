use crate::protocol::{AssetFile, Request, Response};
use crate::sourcemap::SourceMapGenerator;
use crate::transpile::{is_odoo_module, transpile_javascript};
use crate::xml::generate_xml_bundle;
use minify_js::{minify, Session, TopLevelMode};

pub fn compile_js(request: &Request) -> Result<Response, String> {
    let js_files: Vec<&AssetFile> = request.files.iter().filter(|file| file.kind == "js").collect();
    let templates = generate_xml_bundle(request)?;
    let template_bundle = if templates.is_empty() {
        String::new()
    } else {
        format!(
            "\n\n/*******************************************\n*  Templates                               *\n*******************************************/\n\nodoo.define(\"{}.bundle.xml\", [\"@web/core/templates\"], function(require) {{\n\"use strict\";\nconst {{ checkPrimaryTemplateParents, registerTemplate, registerTemplateExtension }} = require(\"@web/core/templates\");\n/* {} */\n{}\n}});\n",
            request.bundle, request.bundle, templates
        )
    };

    if request.debug_assets {
        compile_js_debug(request, &js_files, &template_bundle)
    } else {
        let mut parts = Vec::new();
        for asset in js_files {
            parts.push(minify_asset(asset)?);
        }
        let mut content = parts.join(";\n");
        content.push_str(&template_bundle);
        Ok(Response {
            content: Some(content),
            ..Response::default()
        })
    }
}

fn compile_js_debug(request: &Request, js_files: &[&AssetFile], template_bundle: &str) -> Result<Response, String> {
    let source_root = source_root(&request.asset_url);
    let mut generator = SourceMapGenerator::new(Some(source_root));
    let mut parts = Vec::new();
    let mut content_line_count = 0usize;
    let line_header = 5usize;
    for asset in js_files {
        let raw = raw_js(asset);
        let transpiled = is_odoo_module(&asset.url, &raw);
        let content = if transpiled {
            transpile_javascript(&asset.url, &raw)?
        } else {
            raw.clone()
        };
        if transpiled {
            generator.add_source(&asset.url, &raw, content_line_count, line_header + 3);
        } else {
            generator.add_source(&asset.url, &content, content_line_count, line_header);
        }
        parts.push(js_header_debug(&asset.url, &content));
        content_line_count += content.split('\n').count() + line_header;
    }
    let mut content = parts.join(";\n");
    content.push_str(template_bundle);
    content.push_str("\n\n//# sourceMappingURL=");
    // The Python wrapper rewrites this if needed; keep a placeholder path.
    if request.sourcemap_url.is_empty() {
        content.push_str(&request.asset_url.replace(".js", ".js.map"));
    } else {
        content.push_str(&request.sourcemap_url);
    }
    let map = generator.get_content();
    Ok(Response {
        content: Some(content),
        map: Some(map),
        ..Response::default()
    })
}

fn minify_asset(asset: &AssetFile) -> Result<String, String> {
    let raw = raw_js(asset);
    let content = if is_odoo_module(&asset.url, &raw) {
        transpile_javascript(&asset.url, &raw)?
    } else {
        raw
    };
    // minify-js переименовывает require/odoo.define и ломает загрузчик модулей Odoo.
    // Поэтому после перевода модулей чистим текст без смены имён, ближе к rjsmin.
    let _ = (Session::new(), TopLevelMode::Global, minify);
    Ok(js_header_min(&asset.name, &simple_js_minify(&content)))
}

fn simple_js_minify(content: &str) -> String {
    content
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn raw_js(asset: &AssetFile) -> String {
    if asset.inline.is_empty() {
        asset.content.clone()
    } else {
        asset.inline.clone()
    }
}

fn js_header_min(name: &str, content: &str) -> String {
    format!("\n/* {name} */\n{content}")
}

fn js_header_debug(url: &str, content: &str) -> String {
    let line_count = content.split('\n').count();
    let lines = [format!("Filepath: {url}"), format!("Lines: {line_count}")];
    let length = lines.iter().map(|line| line.len()).max().unwrap_or(0);
    let mut out = vec![
        String::new(),
        format!("/{}*", "*".repeat(length + 5)),
    ];
    for line in lines {
        out.push(format!("*  {line:<length$}  *"));
    }
    out.push(format!("*{}*/", "*".repeat(length + 5)));
    out.push(content.to_string());
    out.join("\n")
}

fn source_root(asset_url: &str) -> String {
    let parts: Vec<&str> = asset_url.split('/').collect();
    let count = parts.len().saturating_sub(2);
    format!("{}/", vec![".."; count].join("/"))
}
