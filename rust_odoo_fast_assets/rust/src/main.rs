mod css;
mod js;
mod protocol;
mod sourcemap;
mod transpile;
mod xml;

use std::io::{self, Read};

use protocol::{Request, Response};

fn main() {
    if std::env::args().any(|arg| arg == "--help" || arg == "-h") {
        println!("rust_odoo_fast_assets: compile Odoo asset bundles");
        return;
    }

    let mut input = String::new();
    if let Err(err) = io::stdin().read_to_string(&mut input) {
        eprintln!("cannot read stdin: {err}");
        std::process::exit(2);
    }

    let request: Request = match serde_json::from_str(&input) {
        Ok(value) => value,
        Err(err) => {
            eprintln!("invalid request JSON: {err}");
            std::process::exit(2);
        }
    };

    match compile(&request) {
        Ok(response) => match serde_json::to_string(&response) {
            Ok(text) => println!("{text}"),
            Err(err) => {
                eprintln!("cannot encode response: {err}");
                std::process::exit(2);
            }
        },
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(1);
        }
    }
}

fn compile(request: &Request) -> Result<Response, String> {
    match request.output.as_str() {
        "js" => js::compile_js(request),
        "css" => css::compile_css_bundle(request),
        "xml" => xml::compile_xml_bundle(request),
        "bin" => css::compile_binary(request),
        other => Err(format!("unknown output kind: {other}")),
    }
}
