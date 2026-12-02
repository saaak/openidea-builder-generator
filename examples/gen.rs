//! Dev tool: read a Java file from stdin, print it with the inner builder
//! inserted (or print the standalone builder file with `--standalone`).
//!
//! ```sh
//! cargo run --example gen -- --prefix with < User.java
//! cargo run --example gen -- --standalone < User.java
//! ```

use openidea_builder_generator::{generate, java};

fn main() {
    let mut text = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut text).expect("read stdin");
    let mut opts = generate::Options::default();
    let mut standalone = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--standalone" => standalone = true,
            "--no-setters" => opts.use_setters = false,
            "--no-factory" => opts.generate_factory = false,
            a if a.starts_with("--style=") => opts.style = a["--style=".len()..].to_owned(),
            a if a.starts_with("--prefix=") => opts.method_prefix = a["--prefix=".len()..].to_owned(),
            a if a.starts_with("--name=") => opts.builder_class_name = a["--name=".len()..].to_owned(),
            a if a.starts_with("--var=") => opts.build_var_name = a["--var=".len()..].to_owned(),
            a if a.starts_with("--factory-location=") => opts.factory_location = a["--factory-location=".len()..].to_owned(),
            a if a.starts_with("--factory-name=") => opts.factory_name = a["--factory-name=".len()..].to_owned(),
            a if a.starts_with("--template-file=") => {
                opts.style = "template".into();
                opts.template = std::fs::read_to_string(&a["--template-file=".len()..]).expect("read template");
            }
            other => panic!("unknown argument {other}"),
        }
    }
    let src = java::Source::parse(&text);
    let class = src.class_at(0).expect("no class in the input");
    if standalone {
        let st = generate::standalone(&src, class, &opts).expect("generate");
        eprintln!("// file: {}", st.file_name);
        print!("{}", st.text);
    } else {
        let built = generate::inner(&src, class, &opts).expect("generate");
        let mut out = text.clone();
        out.insert_str(built.insert_at, &built.text);
        print!("{out}");
    }
}