fn main() {
    match veyro_lib::ipc_specta::export_typescript_bindings() {
        Ok(path) => eprintln!("wrote {}", path.display()),
        Err(e) => {
            eprintln!("export-bindings: {e}");
            std::process::exit(1);
        }
    }
}
