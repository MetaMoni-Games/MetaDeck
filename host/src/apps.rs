use std::path::Path;

use meta_deck_winsys::apps::{
    AppList, PrepCommand, install_default_assets, parse_global_prep_cmds,
};
use serde_json::Value;

use crate::settings::HostDocument;

fn global_prep_cmds(doc: &HostDocument) -> Vec<PrepCommand> {
    let value = match doc.config.get("global_prep_cmd") {
        Some(Value::String(text)) if !text.trim().is_empty() => {
            match serde_json::from_str::<Value>(text) {
                Ok(value) => value,
                Err(error) => {
                    tracing::error!("global_prep_cmd is not valid JSON: {error}");
                    return Vec::new();
                }
            }
        }
        Some(value @ Value::Array(_)) => value.clone(),
        _ => return Vec::new(),
    };
    match parse_global_prep_cmds(&value) {
        Ok(commands) => commands,
        Err(error) => {
            tracing::error!("global_prep_cmd ignored: {error}");
            Vec::new()
        }
    }
}

pub fn load(doc: &HostDocument, assets_dir: &Path) -> AppList {
    if let Err(error) = install_default_assets(assets_dir) {
        tracing::error!("Could not install the default app images: {error}");
    }
    let global = global_prep_cmds(doc);
    match AppList::parse(&doc.apps, &global, assets_dir) {
        Ok(list) => list,
        Err(error) => {
            tracing::error!("Apps ignored, using the default apps: {error}");
            AppList::parse(&HostDocument::default().apps, &global, assets_dir)
                .expect("the default apps parse")
        }
    }
}
