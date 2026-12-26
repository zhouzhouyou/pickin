//! The scanner only sees batches of versioned feature lookups and writes.
use crate::{Feature, Record, VERSION};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    collections::HashMap,
    io::{BufRead, Write},
    path::Path,
    process::Command,
};

pub trait FeatureCache {
    fn get_many(&mut self, version: &str, hashes: &[&str]) -> Result<HashMap<String, Feature>>;
    fn put_many(&mut self, _version: &str, _features: &HashMap<&str, &Feature>) -> Result<()> {
        Ok(())
    }
}

pub(crate) struct Lookup<'a>(pub &'a Path);
impl FeatureCache for Lookup<'_> {
    fn get_many(&mut self, version: &str, hashes: &[&str]) -> Result<HashMap<String, Feature>> {
        let output = Command::new(self.0)
            .arg(version)
            .args(hashes)
            .output()
            .context("cache command")?;
        ensure!(
            output.status.success(),
            "cache command failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let mut hits = HashMap::new();
        for line in std::str::from_utf8(&output.stdout)?.lines() {
            // Older versions may have a different feature schema.
            let value: serde_json::Value = serde_json::from_str(line)?;
            if value["version"] == VERSION {
                let row: Record = serde_json::from_value(value)?;
                hits.insert(row.sha256, row.feature);
            }
        }
        Ok(hits)
    }
}

/// One request and one reply per line. Both directions are flushed before reading.
pub struct JsonLinesCache<R, W>(pub R, pub W);

#[derive(Serialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Request<'a> {
    Get {
        version: &'a str,
        hashes: &'a [&'a str],
    },
    Put {
        version: &'a str,
        features: &'a HashMap<&'a str, &'a Feature>,
    },
}

impl<R: BufRead, W: Write> JsonLinesCache<R, W> {
    fn request(&mut self, req: Request<'_>) -> Result<HashMap<String, Feature>> {
        serde_json::to_writer(&mut self.1, &req)?;
        self.1.write_all(b"\n")?;
        self.1.flush()?;
        let mut reply = String::new();
        ensure!(
            self.0.read_line(&mut reply)? != 0,
            "cache closed before replying"
        );
        serde_json::from_str(&reply).context("cache reply")
    }
}

impl<R: BufRead, W: Write> FeatureCache for JsonLinesCache<R, W> {
    fn get_many(&mut self, version: &str, hashes: &[&str]) -> Result<HashMap<String, Feature>> {
        self.request(Request::Get { version, hashes })
    }
    fn put_many(&mut self, version: &str, features: &HashMap<&str, &Feature>) -> Result<()> {
        self.request(Request::Put { version, features })?;
        Ok(())
    }
}
