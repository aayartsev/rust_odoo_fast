use crate::protocol::{AssetFile, Request, Response};
use regex::Regex;
use roxmltree::{Document, Node};
use std::collections::BTreeSet;

pub fn compile_xml_bundle(request: &Request) -> Result<Response, String> {
    Ok(Response {
        content: Some(generate_xml_bundle(request)?),
        xml_blocks: Some(serde_json::json!([])),
        ..Response::default()
    })
}

pub fn generate_xml_bundle(request: &Request) -> Result<String, String> {
    let templates: Vec<&AssetFile> = request.files.iter().filter(|file| file.kind == "xml").collect();
    if templates.is_empty() {
        return Ok(String::new());
    }

    let mut content = Vec::new();
    let mut names = BTreeSet::new();
    let mut primary_parents = BTreeSet::new();
    let mut extension_parents = BTreeSet::new();

    match collect_templates(&templates) {
        Ok(blocks) => {
            for block in blocks {
                match block {
                    Block::Templates(items) => {
                        for item in items {
                            if let Some(parent) = item.inherit_from.clone() {
                                primary_parents.insert(parent);
                            }
                            names.insert(item.name.clone());
                            content.push(format!(
                                "registerTemplate(\"{}\", `{}`, `{}`);",
                                item.name, item.url, item.template
                            ));
                        }
                    }
                    Block::Extensions(items) => {
                        for (inherit_from, templates) in items {
                            extension_parents.insert(inherit_from.clone());
                            for item in templates {
                                content.push(format!(
                                    "registerTemplateExtension(\"{}\", `{}`, `{}`);",
                                    inherit_from, item.url, item.template
                                ));
                            }
                        }
                    }
                }
            }
        }
        Err(err) => {
            content.push(format!("throw new Error({});", serde_json::to_string(&err).unwrap()));
        }
    }

    let missing_primary: Vec<String> = primary_parents.difference(&names).cloned().collect();
    if !missing_primary.is_empty() {
        content.push(format!(
            "checkPrimaryTemplateParents({});",
            serde_json::to_string(&missing_primary).unwrap()
        ));
    }
    let missing_extension: Vec<String> = extension_parents.difference(&names).cloned().collect();
    if !missing_extension.is_empty() {
        content.push(format!(
            "console.error(\"Missing (extension) parent templates: {}\");",
            missing_extension.join(", ")
        ));
    }
    Ok(content.join("\n"))
}

enum Block {
    Templates(Vec<TemplateItem>),
    Extensions(Vec<(String, Vec<TemplateItem>)>),
}

struct TemplateItem {
    name: String,
    url: String,
    inherit_from: Option<String>,
    template: String,
}

fn collect_templates(files: &[&AssetFile]) -> Result<Vec<Block>, String> {
    let mut blocks = Vec::new();
    for asset in files {
        let raw = if asset.inline.is_empty() {
            asset.content.clone()
        } else {
            asset.inline.clone()
        };
        let document_src = prepare_xml_document(&raw);
        let document = Document::parse(&document_src).map_err(|err| {
            format!("Could not parse file: {err} in file {:?}", asset.url)
        })?;
        let root = document.root_element();
        let nodes: Vec<Node> = if matches!(root.tag_name().name(), "templates" | "odoo" | "template") {
            root.children().filter(|node| node.is_element()).collect()
        } else {
            vec![root]
        };
        for node in nodes {
            let inherit_from = node.attribute("t-inherit").map(str::to_string);
            let inherit_mode = if inherit_from.is_some() {
                Some(node.attribute("t-inherit-mode").unwrap_or("primary"))
            } else {
                None
            };
            if inherit_mode == Some("extension") {
                if !matches!(blocks.last(), Some(Block::Extensions(_))) {
                    blocks.push(Block::Extensions(Vec::new()));
                }
                if let Some(Block::Extensions(items)) = blocks.last_mut() {
                    let key = inherit_from.clone().unwrap_or_default();
                    if let Some((_, list)) = items.iter_mut().find(|(name, _)| *name == key) {
                        list.push(template_item(node, asset, inherit_from.clone())?);
                    } else {
                        items.push((key, vec![template_item(node, asset, inherit_from.clone())?]));
                    }
                }
            } else if let Some(name) = node.attribute("t-name") {
                if !matches!(blocks.last(), Some(Block::Templates(_))) {
                    blocks.push(Block::Templates(Vec::new()));
                }
                if let Some(Block::Templates(items)) = blocks.last_mut() {
                    items.push(TemplateItem {
                        name: name.to_string(),
                        url: asset.url.clone(),
                        inherit_from,
                        template: serialize_template(node),
                    });
                }
            } else {
                return Err(format!("Template name is missing. in file {:?}", asset.url));
            }
        }
    }
    Ok(blocks)
}

fn template_item(node: Node, asset: &AssetFile, inherit_from: Option<String>) -> Result<TemplateItem, String> {
    Ok(TemplateItem {
        name: node.attribute("t-name").unwrap_or("").to_string(),
        url: asset.url.clone(),
        inherit_from,
        template: serialize_template(node),
    })
}

fn prepare_xml_document(raw: &str) -> String {
    let mut content = raw.trim().to_string();
    if content.starts_with("<?xml") {
        if let Some(end) = content.find("?>") {
            content = content[end + 2..].trim().to_string();
        }
    }
    if content.starts_with("<odoo") || content.starts_with("<templates") || content.starts_with("<template")
    {
        content
    } else {
        format!("<templates>{content}</templates>")
    }
}

fn serialize_template(node: Node) -> String {
    let mut xml = serialize_node(node);
    if !xml.contains("xml:space=") {
        if xml.ends_with("/>") {
            xml = format!("{} xml:space=\"preserve\"/>", xml.trim_end_matches("/>").trim_end());
        } else {
            xml = xml.replacen('>', " xml:space=\"preserve\">", 1);
        }
    }
    xml.replace('\\', "\\\\")
        .replace('`', "\\`")
        .replace("${", "\\${")
}

fn serialize_node(node: Node) -> String {
    if node.is_text() {
        return escape_text(node.text().unwrap_or(""));
    }
    if !node.is_element() {
        return String::new();
    }
    let tag = node.tag_name().name();
    let mut out = String::from("<");
    out.push_str(tag);
    for attr in node.attributes() {
        out.push(' ');
        if let Some(ns) = attr.namespace() {
            if ns == "http://www.w3.org/XML/1998/namespace" {
                out.push_str("xml:");
            }
        }
        out.push_str(attr.name());
        out.push_str("=\"");
        out.push_str(&escape_attr(attr.value()));
        out.push('"');
    }
    let children: Vec<Node> = node.children().collect();
    if children.is_empty() {
        out.push_str("/>");
        return out;
    }
    out.push('>');
    for child in children {
        if child.is_comment() {
            continue;
        }
        out.push_str(&serialize_node(child));
    }
    out.push_str("</");
    out.push_str(tag);
    out.push('>');
    out
}

fn escape_text(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn escape_attr(value: &str) -> String {
    escape_text(value).replace('"', "&quot;")
}

pub fn xml_asset_content(content: &str) -> Result<String, String> {
    let prepared = prepare_xml_document(content);
    let document = Document::parse(&prepared).map_err(|err| format!("Invalid XML template: {err}"))?;
    let root = document.root_element();
    if root.tag_name().name() == "templates" || root.tag_name().name() == "template" {
        let mut out = String::new();
        for child in root.children().filter(|node| node.is_element()) {
            out.push_str(&serialize_node(child));
        }
        Ok(out)
    } else {
        Ok(serialize_node(root))
    }
}

#[allow(dead_code)]
fn strip_comments_re() -> Regex {
    Regex::new("<!--.*?-->").unwrap()
}
