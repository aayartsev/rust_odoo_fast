use serde_json::json;
use std::collections::HashMap;

pub struct SourceMapGenerator {
    file: Option<String>,
    source_root: Option<String>,
    sources: Vec<String>,
    source_index: HashMap<String, usize>,
    mappings: Vec<Mapping>,
    sources_contents: HashMap<String, String>,
}

struct Mapping {
    generated_line: usize,
    original_line: usize,
    source: String,
}

impl SourceMapGenerator {
    pub fn new(source_root: Option<String>) -> Self {
        Self {
            file: None,
            source_root,
            sources: Vec::new(),
            source_index: HashMap::new(),
            mappings: Vec::new(),
            sources_contents: HashMap::new(),
        }
    }

    pub fn set_file(&mut self, file: String) {
        self.file = Some(file);
    }

    pub fn add_source(&mut self, source_name: &str, source_content: &str, last_index: usize, start_offset: usize) {
        let source_line_count = source_content.split('\n').count();
        if !self.source_index.contains_key(source_name) {
            self.source_index
                .insert(source_name.to_string(), self.sources.len());
            self.sources.push(source_name.to_string());
        }
        self.sources_contents
            .insert(source_name.to_string(), source_content.to_string());
        if start_offset > 0 {
            self.mappings.push(Mapping {
                generated_line: last_index + 1,
                original_line: 1,
                source: source_name.to_string(),
            });
        }
        for i in 1..=source_line_count {
            self.mappings.push(Mapping {
                generated_line: last_index + i + start_offset,
                original_line: i,
                source: source_name.to_string(),
            });
        }
    }

    pub fn get_content(&self) -> String {
        let mut previous_generated_line = 1usize;
        let mut previous_original_line = 0isize;
        let mut previous_source = 0isize;
        let encoded_column = base64vlq_encode(0);
        let mut mappings = String::new();
        for mapping in &self.mappings {
            if mapping.generated_line != previous_generated_line {
                while mapping.generated_line > previous_generated_line {
                    mappings.push(';');
                    previous_generated_line += 1;
                }
            }
            let source_idx = *self.source_index.get(&mapping.source).unwrap() as isize;
            let source = source_idx - previous_source;
            previous_source = source_idx;
            let line = mapping.original_line as isize - 1 - previous_original_line;
            previous_original_line = mapping.original_line as isize - 1;
            mappings.push_str(&encoded_column);
            mappings.push_str(&base64vlq_encode(source));
            mappings.push_str(&base64vlq_encode(line));
            mappings.push_str(&encoded_column);
        }
        let mut payload = json!({
            "version": 3,
            "sources": self.sources,
            "mappings": mappings,
            "sourcesContent": self.sources.iter().map(|source| self.sources_contents.get(source).cloned().unwrap_or_default()).collect::<Vec<_>>(),
        });
        if let Some(file) = &self.file {
            payload["file"] = json!(file);
        }
        if let Some(root) = &self.source_root {
            payload["sourceRoot"] = json!(root);
        }
        format!(")]}}'\n{}", payload)
    }
}

fn base64vlq_encode(value: isize) -> String {
    const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut v = ((value.abs() as usize) << 1) | usize::from(value < 0);
    let mut out = String::new();
    loop {
        let mut toencode = v & 31;
        v >>= 5;
        if v > 0 {
            toencode |= 32;
        }
        out.push(B64[toencode] as char);
        if v == 0 {
            break;
        }
    }
    out
}
