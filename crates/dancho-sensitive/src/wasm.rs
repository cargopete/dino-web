use wasm_bindgen::prelude::*;

/// One per sensitive chat, held by the tab and dropped with it.
#[wasm_bindgen(js_name = Masker)]
pub struct JsMasker(crate::Masker);

#[wasm_bindgen(js_class = Masker)]
impl JsMasker {
    #[wasm_bindgen(constructor)]
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self(crate::Masker::new())
    }

    pub fn mask(&mut self, text: &str) -> String {
        self.0.mask(text)
    }

    pub fn restore(&self, text: &str) -> String {
        self.0.restore(text)
    }

    /// # Errors
    /// When the bytes are not a table burrmill-ingest will read.
    pub fn table(&mut self, bytes: &[u8]) -> Result<String, JsError> {
        self.0.table(bytes).map_err(|e| JsError::new(&e))
    }

    #[wasm_bindgen(getter)]
    pub fn count(&self) -> usize {
        self.0.len()
    }
}
