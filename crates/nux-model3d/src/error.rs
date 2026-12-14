use std::fmt;

use super::model::SkipReason;

/// Why a model file could not be read. Each reason is one plain sentence the
/// card can show under "This file could not be read".
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadError {
    NotGltf,
    UnsupportedVersion {
        version: String,
    },
    Truncated,
    /// The file breaks a glTF rule; `detail` says which, in plain words.
    Damaged {
        detail: String,
    },
    Draco,
    Meshopt,
    Basis,
    WebP,
    UnsupportedExtension {
        name: String,
    },
    OutsideFile {
        uri: String,
    },
    UnsupportedImage,
    NodeTree,
    NoTriangles,
    /// Everything the default scene would draw is points, lines or
    /// primitives without positions; `reason` is the first one's.
    Undrawable {
        reason: SkipReason,
    },
    TooLarge,
}

impl ReadError {
    pub(super) fn damaged(detail: impl Into<String>) -> Self {
        Self::Damaged {
            detail: detail.into(),
        }
    }
}

impl fmt::Display for ReadError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotGltf => formatter.write_str("It is not a glTF model."),
            Self::UnsupportedVersion { version } => write!(
                formatter,
                "It is a glTF {version} file; the editor reads glTF 2.0."
            ),
            Self::Truncated => formatter.write_str("The file is cut short."),
            Self::Damaged { detail } => write!(formatter, "The file is damaged: {detail}."),
            Self::Draco => formatter.write_str(
                "Its meshes are compressed with Draco, which the editor does not decode.",
            ),
            Self::Meshopt => formatter.write_str(
                "Its data is compressed with meshopt, which the editor does not decode.",
            ),
            Self::Basis => formatter.write_str(
                "Its textures are Basis Universal (KTX2), which the editor does not decode.",
            ),
            Self::WebP => formatter
                .write_str("Its textures are WebP; the editor reads PNG and JPEG textures."),
            Self::UnsupportedExtension { name } => write!(
                formatter,
                "It needs the glTF extension {name}, which the editor does not read."
            ),
            Self::OutsideFile { uri } => write!(
                formatter,
                "It refers to the outside file \"{uri}\"; the editor reads only self-contained files."
            ),
            Self::UnsupportedImage => {
                formatter.write_str("One of its textures is not a PNG or JPEG image.")
            }
            Self::NodeTree => formatter
                .write_str("Its node tree loops back on itself or gives a node two parents."),
            Self::NoTriangles => formatter.write_str("It has no triangles to draw."),
            Self::Undrawable { reason } => write!(formatter, "{reason}"),
            Self::TooLarge => {
                formatter.write_str("It holds more data than the editor can read at once.")
            }
        }
    }
}

impl std::error::Error for ReadError {}
