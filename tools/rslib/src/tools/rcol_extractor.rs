use crate::tools::{Extractor, Result, is_output_newer};
use rsz::LayoutMap;
use rsz::rsz::rcol::Rcol;
use std::fs::File;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct RcolExtractor {
    _raw_layout_map: String,
    layout_map: LayoutMap<'static>,
    force: bool,
}

impl RcolExtractor {
    pub fn new<P: AsRef<Path>>(rsz_layouts_path: P) -> Result<Self> {
        let raw = std::io::read_to_string(File::open(rsz_layouts_path)?)?;
        let layout_map: LayoutMap = serde_json::from_str(&raw)?;

        // SAFETY:
        // - The referenced string is owned by the struct, and won't be dropped until the struct is.
        // - We never hand out a mutable reference to the underlying string, so references will never be invalid.
        let layout_map: LayoutMap<'static> = unsafe { std::mem::transmute(layout_map) };

        Ok(Self {
            _raw_layout_map: raw,
            layout_map,
            force: false,
        })
    }

    pub fn with_force(mut self, force: bool) -> Self {
        self.force = force;
        self
    }

    pub fn run<I, O>(&self, input: I, output: O) -> Result<PathBuf>
    where
        I: AsRef<Path>,
        O: AsRef<Path>,
    {
        let input = input.as_ref();
        let output = output.as_ref();

        if !self.force && is_output_newer(input, output)? {
            return Ok(output.to_owned());
        }

        let doc = Rcol::load(input, &self.layout_map)?;
        let out_file = File::create(output)?;

        serde_json::to_writer_pretty(out_file, &doc.request_sets)?;
        Ok(output.to_owned())
    }
}

impl Extractor for RcolExtractor {
    fn extract(&self, in_path: &Path, out_path: &Path, indexes: &[u8]) -> Result<Vec<PathBuf>> {
        assert!(
            indexes.is_empty(),
            "indexes argument is not yet supported by RcolExtractor"
        );

        Ok(vec![self.run(in_path, out_path)?])
    }
}
