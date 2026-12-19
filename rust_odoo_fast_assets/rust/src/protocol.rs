use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Deserialize)]
pub struct Request {
    pub bundle: String,
    pub output: String,
    #[serde(default)]
    pub binary_extension: Option<String>,
    #[serde(default)]
    pub debug_assets: bool,
    #[serde(default)]
    pub rtl: bool,
    #[serde(default)]
    pub autoprefix: bool,
    #[serde(default)]
    pub css_urls: HashMap<String, String>,
    #[serde(default)]
    pub bootstrap_path: String,
    #[serde(default)]
    pub rtlcss_config: String,
    #[serde(default)]
    pub addon_paths: Vec<String>,
    #[serde(default)]
    pub asset_url: String,
    #[serde(default)]
    pub sourcemap_url: String,
    #[serde(default)]
    pub files: Vec<AssetFile>,
}

#[derive(Debug, Deserialize)]
pub struct AssetFile {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub extension: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub content_b64: String,
    #[serde(default)]
    pub inline: String,
}

#[derive(Debug, Serialize, Default)]
pub struct Response {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub map: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_b64: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub css_errors: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xml_blocks: Option<serde_json::Value>,
}
