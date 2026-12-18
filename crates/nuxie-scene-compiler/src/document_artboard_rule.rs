const DEFAULT_WIDTH: f32 = 390.0;
const DEFAULT_HEIGHT: f32 = 844.0;
pub const DEFAULT_BACKGROUND_COLOR: u32 = 0xffff_ffff;

/// Canonicalize a durable artboard's authored dimensions for Rive's `f32`
/// geometry domain.
///
/// Width and height are one semantic value: if either axis is missing,
/// non-finite, non-positive, or cannot survive narrowing to a positive finite
/// `f32`, both axes use the default artboard size. Document lowering, package
/// metadata, and the final artboard declaration all call this same rule.
pub fn canonical_artboard_dimensions(width: Option<f64>, height: Option<f64>) -> (f32, f32) {
    let positive_f32 = |value: Option<f64>| {
        let value = value.filter(|value| value.is_finite() && *value > 0.0)? as f32;
        (value.is_finite() && value > 0.0).then_some(value)
    };

    match (positive_f32(width), positive_f32(height)) {
        (Some(width), Some(height)) => (width, height),
        _ => (DEFAULT_WIDTH, DEFAULT_HEIGHT),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentArtboardObject {
    Artboard,
    BackgroundShape,
    BackgroundRectangle,
    BackgroundFill,
    BackgroundColor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentArtboardParent {
    Backboard,
    Artboard,
    Object(DocumentArtboardObject),
}

#[derive(Debug, Clone, PartialEq)]
pub struct DocumentArtboardSpec {
    pub name: String,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DocumentArtboardShapeSpec {
    pub name: String,
    pub translate_x: f32,
    pub translate_y: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DocumentArtboardRectangleSpec {
    pub name: String,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentArtboardFillRule {
    NonZero,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DocumentArtboardFillSpec {
    pub name: String,
    pub rule: DocumentArtboardFillRule,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DocumentArtboardColorSpec {
    pub name: String,
    pub color: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DocumentArtboardObjectSpec {
    Artboard(DocumentArtboardSpec),
    BackgroundShape(DocumentArtboardShapeSpec),
    BackgroundRectangle(DocumentArtboardRectangleSpec),
    BackgroundFill(DocumentArtboardFillSpec),
    BackgroundColor(DocumentArtboardColorSpec),
}

impl DocumentArtboardObjectSpec {
    pub const fn object(&self) -> DocumentArtboardObject {
        match self {
            Self::Artboard(_) => DocumentArtboardObject::Artboard,
            Self::BackgroundShape(_) => DocumentArtboardObject::BackgroundShape,
            Self::BackgroundRectangle(_) => DocumentArtboardObject::BackgroundRectangle,
            Self::BackgroundFill(_) => DocumentArtboardObject::BackgroundFill,
            Self::BackgroundColor(_) => DocumentArtboardObject::BackgroundColor,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DocumentArtboardObjectDeclaration<'a> {
    pub artboard_id: &'a str,
    pub parent: DocumentArtboardParent,
    pub spec: DocumentArtboardObjectSpec,
}

impl DocumentArtboardObjectDeclaration<'_> {
    pub fn object(&self) -> DocumentArtboardObject {
        self.spec.object()
    }
}

pub trait DocumentArtboardSink<'a> {
    fn object(&mut self, declaration: DocumentArtboardObjectDeclaration<'a>);
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DocumentArtboardInput<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub width: f32,
    pub height: f32,
    pub include_background: bool,
}

pub fn mount_document_artboard<'a>(
    input: DocumentArtboardInput<'a>,
    sink: &mut impl DocumentArtboardSink<'a>,
) {
    let (width, height) =
        canonical_artboard_dimensions(Some(f64::from(input.width)), Some(f64::from(input.height)));
    sink.object(DocumentArtboardObjectDeclaration {
        artboard_id: input.id,
        parent: DocumentArtboardParent::Backboard,
        spec: DocumentArtboardObjectSpec::Artboard(DocumentArtboardSpec {
            name: input.name.to_string(),
            width,
            height,
        }),
    });

    if !input.include_background {
        return;
    }

    sink.object(DocumentArtboardObjectDeclaration {
        artboard_id: input.id,
        parent: DocumentArtboardParent::Artboard,
        spec: DocumentArtboardObjectSpec::BackgroundShape(DocumentArtboardShapeSpec {
            name: format!("{} Background Shape", input.name),
            translate_x: width / 2.0,
            translate_y: height / 2.0,
        }),
    });
    sink.object(DocumentArtboardObjectDeclaration {
        artboard_id: input.id,
        parent: DocumentArtboardParent::Object(DocumentArtboardObject::BackgroundShape),
        spec: DocumentArtboardObjectSpec::BackgroundRectangle(DocumentArtboardRectangleSpec {
            name: format!("{} Background Rectangle", input.name),
            width,
            height,
        }),
    });
    sink.object(DocumentArtboardObjectDeclaration {
        artboard_id: input.id,
        parent: DocumentArtboardParent::Object(DocumentArtboardObject::BackgroundShape),
        spec: DocumentArtboardObjectSpec::BackgroundFill(DocumentArtboardFillSpec {
            name: format!("{} Background Fill", input.name),
            rule: DocumentArtboardFillRule::NonZero,
        }),
    });
    sink.object(DocumentArtboardObjectDeclaration {
        artboard_id: input.id,
        parent: DocumentArtboardParent::Object(DocumentArtboardObject::BackgroundFill),
        spec: DocumentArtboardObjectSpec::BackgroundColor(DocumentArtboardColorSpec {
            name: format!("{} Background Color", input.name),
            color: DEFAULT_BACKGROUND_COLOR,
        }),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct CapturingSink<'a> {
        declarations: Vec<DocumentArtboardObjectDeclaration<'a>>,
    }

    impl<'a> DocumentArtboardSink<'a> for CapturingSink<'a> {
        fn object(&mut self, declaration: DocumentArtboardObjectDeclaration<'a>) {
            self.declarations.push(declaration);
        }
    }

    #[test]
    fn declares_one_normalized_artboard_when_background_is_excluded() {
        let mut sink = CapturingSink::default();

        mount_document_artboard(
            DocumentArtboardInput {
                id: "screen",
                name: "Screen",
                width: f32::NAN,
                height: -1.0,
                include_background: false,
            },
            &mut sink,
        );

        assert_eq!(
            sink.declarations,
            vec![DocumentArtboardObjectDeclaration {
                artboard_id: "screen",
                parent: DocumentArtboardParent::Backboard,
                spec: DocumentArtboardObjectSpec::Artboard(DocumentArtboardSpec {
                    name: "Screen".to_string(),
                    width: DEFAULT_WIDTH,
                    height: DEFAULT_HEIGHT,
                }),
            }]
        );
    }

    #[test]
    fn included_background_declares_the_complete_semantic_subtree() {
        let mut sink = CapturingSink::default();

        mount_document_artboard(
            DocumentArtboardInput {
                id: "screen",
                name: "Screen",
                width: 320.0,
                height: 640.0,
                include_background: true,
            },
            &mut sink,
        );

        assert_eq!(
            sink.declarations,
            vec![
                DocumentArtboardObjectDeclaration {
                    artboard_id: "screen",
                    parent: DocumentArtboardParent::Backboard,
                    spec: DocumentArtboardObjectSpec::Artboard(DocumentArtboardSpec {
                        name: "Screen".to_string(),
                        width: 320.0,
                        height: 640.0,
                    }),
                },
                DocumentArtboardObjectDeclaration {
                    artboard_id: "screen",
                    parent: DocumentArtboardParent::Artboard,
                    spec: DocumentArtboardObjectSpec::BackgroundShape(DocumentArtboardShapeSpec {
                        name: "Screen Background Shape".to_string(),
                        translate_x: 160.0,
                        translate_y: 320.0,
                    },),
                },
                DocumentArtboardObjectDeclaration {
                    artboard_id: "screen",
                    parent: DocumentArtboardParent::Object(DocumentArtboardObject::BackgroundShape,),
                    spec: DocumentArtboardObjectSpec::BackgroundRectangle(
                        DocumentArtboardRectangleSpec {
                            name: "Screen Background Rectangle".to_string(),
                            width: 320.0,
                            height: 640.0,
                        },
                    ),
                },
                DocumentArtboardObjectDeclaration {
                    artboard_id: "screen",
                    parent: DocumentArtboardParent::Object(DocumentArtboardObject::BackgroundShape,),
                    spec: DocumentArtboardObjectSpec::BackgroundFill(DocumentArtboardFillSpec {
                        name: "Screen Background Fill".to_string(),
                        rule: DocumentArtboardFillRule::NonZero,
                    }),
                },
                DocumentArtboardObjectDeclaration {
                    artboard_id: "screen",
                    parent: DocumentArtboardParent::Object(DocumentArtboardObject::BackgroundFill,),
                    spec: DocumentArtboardObjectSpec::BackgroundColor(DocumentArtboardColorSpec {
                        name: "Screen Background Color".to_string(),
                        color: DEFAULT_BACKGROUND_COLOR,
                    },),
                },
            ]
        );
    }

    #[test]
    fn background_center_and_sizes_normalize_as_one_dimension_pair() {
        let mut sink = CapturingSink::default();
        mount_document_artboard(
            DocumentArtboardInput {
                id: "screen",
                name: "Screen",
                width: -2.0,
                height: f32::INFINITY,
                include_background: true,
            },
            &mut sink,
        );

        let DocumentArtboardObjectSpec::Artboard(artboard) = &sink.declarations[0].spec else {
            panic!("first declaration must be the artboard");
        };
        assert_eq!(
            (artboard.width, artboard.height),
            (DEFAULT_WIDTH, DEFAULT_HEIGHT)
        );

        let DocumentArtboardObjectSpec::BackgroundShape(shape) = &sink.declarations[1].spec else {
            panic!("second declaration must be the background shape");
        };
        assert_eq!(shape.translate_x, DEFAULT_WIDTH / 2.0);
        assert_eq!(shape.translate_y, DEFAULT_HEIGHT / 2.0);

        let DocumentArtboardObjectSpec::BackgroundRectangle(rectangle) = &sink.declarations[2].spec
        else {
            panic!("third declaration must be the background rectangle");
        };
        assert_eq!(
            (rectangle.width, rectangle.height),
            (DEFAULT_WIDTH, DEFAULT_HEIGHT)
        );
    }
}
