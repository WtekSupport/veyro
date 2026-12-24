#[cfg(test)]
mod tests {
    use crate::tools::mcp_voice_console::import_export::import_mcp_servers;

    #[test]
    fn import_stdio_mcp_servers_json() {
        let json = r#"{
  "mcpServers": {
    "fs": {
      "command": "npx",
      "args": ["-y", "server"]
    }
  }
}"#;
        let imported = import_mcp_servers(json).expect("import");
        assert_eq!(imported.len(), 1);
        assert_eq!(imported[0].name, "fs");
        assert_eq!(imported[0].command.as_deref(), Some("npx"));
        assert_eq!(imported[0].args, vec!["-y", "server"]);
    }
}
