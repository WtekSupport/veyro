use crate::error::ConfigError;

const SERVICE: &str = "com.mkdee.veyro";

fn entry(server_id: &str, key: &str) -> Result<keyring::Entry, ConfigError> {
    let user = format!("mcp.{server_id}.{key}");
    keyring::Entry::new(SERVICE, &user).map_err(|error| ConfigError::Write(error.to_string()))
}

pub fn save_secret(server_id: &str, key: &str, value: &str) -> Result<(), ConfigError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return clear_secret(server_id, key);
    }
    entry(server_id, key)?
        .set_password(trimmed)
        .map_err(|error| ConfigError::Write(error.to_string()))
}

pub fn load_secret(server_id: &str, key: &str) -> Result<String, ConfigError> {
    entry(server_id, key)?
        .get_password()
        .map_err(|error| ConfigError::Read(error.to_string()))
}

pub fn clear_secret(server_id: &str, key: &str) -> Result<(), ConfigError> {
    match entry(server_id, key) {
        Ok(entry) => match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(ConfigError::Write(error.to_string())),
        },
        Err(error) => Err(error),
    }
}

pub fn delete_server_secrets(server_id: &str, env_keys: &[String], header_keys: &[String]) {
    for key in env_keys.iter().chain(header_keys.iter()) {
        let _ = clear_secret(server_id, key);
    }
}
