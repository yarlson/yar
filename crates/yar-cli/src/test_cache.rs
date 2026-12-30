//! Remembers which tests passed, so that `yar test` can skip them.

use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};

/// The tests of one entry path that passed in one build environment.
pub struct TestCache {
    file: PathBuf,
    environment: String,
    passed: BTreeSet<String>,
}

impl TestCache {
    /// Reads the saved results. A missing file and a file from another
    /// environment both mean that no test is known to pass.
    pub fn open(cache_dir: &Path, entry: &Path, environment: &[&[u8]]) -> io::Result<Self> {
        let entry = fs::canonicalize(entry)?;
        let file = cache_dir
            .join("tests")
            .join(digest(&[entry.as_os_str().as_encoded_bytes()]));
        let environment = digest(environment);
        let saved = match fs::read_to_string(&file) {
            Ok(saved) => saved,
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error),
        };
        let mut lines = saved.lines();
        let passed = if lines.next() == Some(environment.as_str()) {
            lines.map(str::to_string).collect()
        } else {
            BTreeSet::new()
        };
        Ok(Self {
            file,
            environment,
            passed,
        })
    }

    pub fn has_passed(&self, fingerprint: &str) -> bool {
        self.passed.contains(fingerprint)
    }

    /// Replaces the saved results.
    pub fn save(&self, passed: &BTreeSet<&str>) -> io::Result<()> {
        if passed
            .iter()
            .copied()
            .eq(self.passed.iter().map(String::as_str))
        {
            return Ok(());
        }
        if let Some(parent) = self.file.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut content = format!("{}\n", self.environment);
        for fingerprint in passed {
            content.push_str(fingerprint);
            content.push('\n');
        }
        // A rename keeps a concurrent run from reading half of the file.
        let temporary = self.file.with_extension(std::process::id().to_string());
        fs::write(&temporary, content)?;
        fs::rename(&temporary, &self.file).inspect_err(|_| {
            let _ = fs::remove_file(&temporary);
        })
    }
}

fn digest(parts: &[&[u8]]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
