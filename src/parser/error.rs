//! XML parsing error types.

/// XML parsing errors that occur during document parsing.
#[derive(Debug, Clone, PartialEq)]
pub enum ParseError {
    /// Parse error at a specific position
    AtPosition {
        /// Position in the input where the error occurred
        position: u64,
        /// Error message
        message: String,
    },
    /// Memory limit exceeded
    MemoryLimitExceeded {
        /// Memory used (bytes)
        used: usize,
        /// Maximum allowed (bytes)
        max: usize,
    },
    /// Text decode error
    TextDecodeError {
        /// Error message
        message: String,
    },
    /// Attribute value decode error
    AttributeDecodeError {
        /// Error message
        message: String,
    },
    /// Attribute parsing error
    AttributeError {
        /// Error message
        message: String,
    },
    /// Generic parse error (from quick_xml or other sources)
    Generic {
        /// Error message
        message: String,
    },
    /// The input is not well-formed (e.g. an illegal XML character).
    NotWellFormed {
        /// Error message
        message: String,
    },
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParseError::AtPosition { position, message } => {
                write!(f, "parse error at position {}: {}", position, message)
            }
            ParseError::MemoryLimitExceeded { used, max } => {
                write!(f, "memory limit exceeded: {} > {}", used, max)
            }
            ParseError::TextDecodeError { message } => {
                write!(f, "text decode error: {}", message)
            }
            ParseError::AttributeDecodeError { message } => {
                write!(f, "attribute value decode error: {}", message)
            }
            ParseError::AttributeError { message } => {
                write!(f, "attribute error: {}", message)
            }
            ParseError::Generic { message } => {
                write!(f, "{}", message)
            }
            ParseError::NotWellFormed { message } => {
                write!(f, "not well-formed: {}", message)
            }
        }
    }
}

impl std::error::Error for ParseError {}

impl ParseError {
    /// The error for a tokenizer error at `position`.
    ///
    /// quick-xml checks that the input is UTF-8 as it reads; invalid UTF-8
    /// is reported as [`Error::Utf8`](crate::error::Error::Utf8), as when
    /// fastxml checked the bytes of each event itself.
    pub(crate) fn from_reader(err: quick_xml::Error, position: u64) -> crate::error::Error {
        match err {
            quick_xml::Error::Encoding(quick_xml::encoding::EncodingError::Utf8(e)) => e.into(),
            err => ParseError::AtPosition {
                position,
                message: err.to_string(),
            }
            .into(),
        }
    }
}
