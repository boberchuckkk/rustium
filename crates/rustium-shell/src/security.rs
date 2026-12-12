//! Document security context assembled by the shell (ADR-0033).
//!
//! `rustium-security` owns the `Origin` and `CspPolicy` types; this
//! module only combines meta policies, response-header policies and the
//! origin supplied by the embedder into one value that every PEP can
//! consume. No policy decision is duplicated here.

use rustium_security::{CspPolicy, Origin, StoragePartition};
use rustium_webapi::DomPolicy;

use crate::LocalImageResolver;

/// Security context of one loaded document.
///
/// Callers start from [`Self::local_file`] or a navigation origin, add
/// the parsed `<meta>` policy and response headers, and pass the result
/// to the page/session constructors. Cloning is cheap enough for the
/// diagnostic paths; all policy checks stay in `rustium-security`.
#[derive(Debug, Clone)]
pub struct DocumentSecurity {
    origin: Origin,
    csp: CspPolicy,
    block_third_party: bool,
}

impl DocumentSecurity {
    /// Conservative diagnostic default: an opaque local origin, no CSP
    /// and no third-party blocking. This preserves v0.1.0 behavior for
    /// callers that do not supply a navigation context.
    ///
    /// # Panics
    /// Panics only if the hard-coded `http://localhost` literal is not
    /// a valid origin; it is a static constant and cannot be.
    #[must_use]
    pub fn local_file() -> Self {
        Self {
            origin: Origin::parse("http://localhost").expect("valid diagnostic origin"),
            csp: CspPolicy::default(),
            block_third_party: false,
        }
    }

    /// Sets the document origin from a validated navigation URL.
    #[must_use]
    pub fn with_origin(mut self, origin: Origin) -> Self {
        self.origin = origin;
        self
    }

    /// Adds a CSP parsed from `<meta http-equiv>`. Repeated calls
    /// intersect policies, so a stricter meta policy never gets widened.
    #[must_use]
    pub fn with_meta_csp(mut self, csp: &CspPolicy) -> Self {
        self.csp = self.csp.intersect(csp);
        self
    }

    /// Adds CSPs from HTTP response headers named
    /// `Content-Security-Policy`. Header policies intersect with the
    /// meta policy (ADR-0033).
    #[must_use]
    pub fn with_response_headers(mut self, headers: &[(String, String)]) -> Self {
        let values: Vec<&str> = headers
            .iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case("content-security-policy"))
            .map(|(_, value)| value.as_str())
            .collect();
        if !values.is_empty() {
            self.csp = self.csp.intersect(&CspPolicy::from_headers(values));
        }
        self
    }

    /// Enables or disables conservative third-party blocking.
    #[must_use]
    pub fn with_block_third_party(mut self, block: bool) -> Self {
        self.block_third_party = block;
        self
    }

    /// Returns the document origin.
    #[must_use]
    pub const fn origin(&self) -> &Origin {
        &self.origin
    }

    /// Returns the combined CSP.
    #[must_use]
    pub const fn csp(&self) -> &CspPolicy {
        &self.csp
    }

    /// Returns the storage partition key for this document.
    #[must_use]
    pub fn storage_partition(&self) -> StoragePartition {
        StoragePartition::for_document(&self.origin)
    }

    /// Builds the DOM/script policy consumed by `rustium-webapi`.
    #[must_use]
    pub fn dom_policy(&self) -> DomPolicy {
        DomPolicy {
            document: self.origin.clone(),
            csp: self.csp.clone(),
            block_third_party: self.block_third_party,
        }
    }

    /// Builds the local/data-only image resolver for this document.
    #[must_use]
    pub fn image_resolver(&self, base_dir: Option<std::path::PathBuf>) -> LocalImageResolver {
        LocalImageResolver {
            base_dir,
            csp: self.csp.clone(),
            document: self.origin.clone(),
        }
    }
}
