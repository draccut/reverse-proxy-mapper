use serde::Deserialize;
use std::fs;
use quick_xml::de::from_str;

#[derive(Debug, Deserialize)]
pub struct ProxiesConfig {
    #[serde(rename = "proxy")]
    pub proxies: Vec<ProxyConfig>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct ProxyConfig {
    pub name: Option<String>,
    pub backend: String,
    pub listen: String,
    pub path: String, // z.B. "/games"
}

pub fn load_config(path: &str) -> ProxiesConfig {
    let xml = fs::read_to_string(path).unwrap_or_else(|e| panic!("config.xml konnte nicht gelesen werden: {}", e));
    from_str(&xml).unwrap_or_else(|e| panic!("config.xml Parse-Fehler: {}", e))
}

