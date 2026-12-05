//! Turning a plot's SVG into a PNG file.
//!
//! Plots are SVG all the way through the studio; PNG exists only because
//! slides, chat and most journals' submission forms want pixels.

use std::sync::{Arc, LazyLock};

use resvg::{tiny_skia, usvg};

/// Pixels per SVG unit. Two gives a figure that stays sharp on a high-density
/// screen and at print size without making an enormous file.
pub const SCALE: f32 = 2.0;

/// Common PNG export resolution presets (relative to SVG logical units).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScalePreset {
    /// 1× logical size (fast, compact for chat/web).
    Standard1x,
    /// 2× logical size (crisp Retina / slide quality).
    Retina2x,
    /// 4× logical size (high-DPI journal / poster print quality).
    Print4x,
}

impl ScalePreset {
    pub fn scale(self) -> f32 {
        match self {
            Self::Standard1x => 1.0,
            Self::Retina2x => 2.0,
            Self::Print4x => 4.0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Standard1x => "1×",
            Self::Retina2x => "2×",
            Self::Print4x => "4×",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Standard1x => Self::Retina2x,
            Self::Retina2x => Self::Print4x,
            Self::Print4x => Self::Standard1x,
        }
    }
}

/// System fonts scanned once per process; axis labels and titles are text and
/// would be dropped without them, and rescanning every export is slow.
static SYSTEM_FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
    let mut db = usvg::fontdb::Database::new();
    db.load_system_fonts();
    Arc::new(db)
});

/// Render `svg` to PNG bytes on a white background.
pub fn png(svg: &str, scale: f32) -> Result<Vec<u8>, String> {
    let options = usvg::Options {
        fontdb: SYSTEM_FONTS.clone(),
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_str(svg, &options)
        .map_err(|error| format!("The plot is not valid SVG: {error}"))?;
    let size = tree
        .size()
        .to_int_size()
        .scale_by(scale)
        .ok_or("The plot has no size")?;
    let mut pixmap = tiny_skia::Pixmap::new(size.width(), size.height())
        .ok_or("The plot is too large to render")?;
    // Plots are drawn for a light page and most have no background of their
    // own; transparent would turn black in viewers that ignore alpha.
    pixmap.fill(tiny_skia::Color::WHITE);
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap
        .encode_png()
        .map_err(|error| format!("Cannot encode the PNG: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="30"><rect x="0" y="0" width="20" height="30" fill="red"/></svg>"#;

    #[test]
    fn renders_at_the_requested_scale_on_white() {
        let bytes = png(SQUARE, 2.0).unwrap();
        let pixmap = tiny_skia::Pixmap::decode_png(&bytes).unwrap();
        assert_eq!((pixmap.width(), pixmap.height()), (80, 60));
        let left = pixmap.pixel(10, 30).unwrap();
        assert_eq!((left.red(), left.green(), left.blue()), (255, 0, 0));
        // Nothing is drawn on the right half; it is white, not transparent.
        let right = pixmap.pixel(70, 30).unwrap();
        assert_eq!(
            (right.red(), right.green(), right.blue(), right.alpha()),
            (255, 255, 255, 255)
        );
    }

    #[test]
    fn scale_presets_cycle_through_expected_factors() {
        let mut p = ScalePreset::Retina2x;
        assert_eq!((p.scale(), p.label()), (2.0, "2×"));
        p = p.next();
        assert_eq!((p.scale(), p.label()), (4.0, "4×"));
        p = p.next();
        assert_eq!((p.scale(), p.label()), (1.0, "1×"));
        p = p.next();
        assert_eq!(p, ScalePreset::Retina2x);
    }

    #[test]
    fn rejects_text_that_is_not_svg() {
        assert!(png("not a plot", 2.0).is_err());
    }

    #[test]
    fn a_real_plot_from_the_session_renders() {
        use crate::session::{Command, Event, ResultView, Session};
        let (session, mut events) = Session::start();
        session.send(Command::Run {
            source: "plot({x: [1, 2, 3], y: [1, 4, 9], title: \"Quadratic\"})".to_string(),
            file: None,
            echo_value: true,
            trace: false,
            line_offset: 0,
        });
        let mut svg = None;
        loop {
            match futures::executor::block_on(futures::StreamExt::next(&mut events)) {
                Some(Event::Result(ResultView::Plot(plot))) => svg = Some(plot),
                Some(Event::Finished { error, .. }) => {
                    assert_eq!(error, None);
                    break;
                }
                Some(_) => {}
                None => panic!("the session ended early"),
            }
        }
        let bytes = png(&svg.expect("the run displayed no plot"), SCALE).unwrap();
        let pixmap = tiny_skia::Pixmap::decode_png(&bytes).unwrap();
        assert!(pixmap.width() > 200 && pixmap.height() > 200);
    }
}
