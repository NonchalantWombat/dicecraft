use glam::Vec2;
use lyon_path::geom::euclid::Point2D;
use lyon_path::iterator::PathIterator;
use lyon_path::Path;
use ttf_parser::{Face, OutlineBuilder};

/// A 2D closed polygon contour (without repeating the first vertex at the end).
pub type Contour = Vec<Vec2>;

/// Extract flattened 2D contours from a text string using a TrueType/OpenType font,
/// returning both the normalized contours (centered at origin, max(w,h) = 1.0) and
/// the original un-normalized `max(width, height)` extent in em-units (used to equalize
/// typographic font sizes across single-digit and multi-digit faces).
pub fn text_to_contours_with_extent(
    text: &str,
    font_bytes: &[u8],
    underline_6_9: bool,
    tolerance: f32,
) -> Result<(Vec<Contour>, f32), String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok((Vec::new(), 1.0));
    }

    let face = Face::parse(font_bytes, 0).map_err(|e| format!("Font parse error: {e:?}"))?;
    let units_per_em = face.units_per_em() as f32;
    let scale = 1.0 / units_per_em.max(1.0);

    let mut raw_contours: Vec<Contour> = Vec::new();
    let mut cursor_x: f32 = 0.0;
    let mut prev_glyph = None;

    for ch in text.chars() {
        let Some(gid) = face.glyph_index(ch) else {
            cursor_x += 0.35;
            prev_glyph = None;
            continue;
        };

        if let Some(prev) = prev_glyph {
            if let Some(kern) = face.tables().kern.and_then(|k| {
                k.subtables
                    .into_iter()
                    .find_map(|st| st.glyphs_kerning(prev, gid))
            }) {
                cursor_x += (kern as f32) * scale;
            }
        }

        let mut builder = TtfPathBuilder::new(cursor_x, scale);
        if face.outline_glyph(gid, &mut builder).is_some() {
            let path = builder.finish();
            extract_flattened_contours(&path, tolerance, &mut raw_contours);
        }

        let advance = face
            .glyph_hor_advance(gid)
            .map(|a| (a as f32) * scale)
            .unwrap_or(0.5);
        cursor_x += advance;
        prev_glyph = Some(gid);
    }

    if raw_contours.is_empty() {
        return Ok((Vec::new(), 1.0));
    }

    // Add a clean underline bar for "6" or "9" if requested.
    if underline_6_9 && (text == "6" || text == "9") {
        if let Some((min, max)) = contours_bounds(&raw_contours) {
            let w = (max.x - min.x) * 0.72;
            let cx = (min.x + max.x) * 0.5;
            let bar_h = (max.y - min.y) * 0.095;
            let bar_top = min.y - (max.y - min.y) * 0.11;
            let bar_bot = bar_top - bar_h;
            let half_w = w * 0.5;
            raw_contours.push(vec![
                Vec2::new(cx - half_w, bar_bot),
                Vec2::new(cx + half_w, bar_bot),
                Vec2::new(cx + half_w, bar_top),
                Vec2::new(cx - half_w, bar_top),
            ]);
        }
    }

    let raw_extent = contours_bounds(&raw_contours)
        .map(|(min, max)| (max.x - min.x).max(max.y - min.y).max(1e-4))
        .unwrap_or(1.0);

    Ok((normalize_contours(raw_contours), raw_extent))
}

/// Extract flattened 2D contours from a text string using a TrueType/OpenType font.
/// Coordinates are normalized so the combined glyph bounding box is centered at (0, 0)
/// with max(width, height) = 1.0 (before per-face scaling).
pub fn text_to_contours(
    text: &str,
    font_bytes: &[u8],
    underline_6_9: bool,
    tolerance: f32,
) -> Result<Vec<Contour>, String> {
    text_to_contours_with_extent(text, font_bytes, underline_6_9, tolerance).map(|(c, _)| c)
}

/// Extract flattened 2D contours from an SVG document string.
/// Coordinates are flipped from SVG Y-down to face-local Y-up and normalized to [-0.5, 0.5].
pub fn svg_to_contours(svg_source: &str, tolerance: f32) -> Result<Vec<Contour>, String> {
    let opt = usvg::Options::default();
    let tree = usvg::Tree::from_str(svg_source, &opt)
        .map_err(|e| format!("SVG parse error: {e}"))?;

    let mut raw_contours = Vec::new();
    collect_usvg_group(tree.root(), tolerance, &mut raw_contours);

    if raw_contours.is_empty() {
        return Err("SVG contains no filled vector paths".into());
    }

    Ok(normalize_contours(raw_contours))
}

/// Generate traditional circular D6 pip (dot) contours for values `1..=6`,
/// centered in the canonical `[-0.5, 0.5]` glyph box so all faces have uniform pip radii.
pub fn d6_pips_to_contours(value: u8, tolerance: f32) -> Vec<Contour> {
    let d: f32 = 0.31;
    let r: f32 = 0.11;
    let centers: &[(f32, f32)] = match value {
        1 => &[(0.0, 0.0)],
        2 => &[(-d, d), (d, -d)],
        3 => &[(-d, d), (0.0, 0.0), (d, -d)],
        4 => &[(-d, d), (d, d), (-d, -d), (d, -d)],
        5 => &[(-d, d), (d, d), (0.0, 0.0), (-d, -d), (d, -d)],
        6 => &[(-d, d), (d, d), (-d, 0.0), (d, 0.0), (-d, -d), (d, -d)],
        _ => &[],
    };
    if centers.is_empty() {
        return Vec::new();
    }

    let tol = tolerance.clamp(0.00005, 0.02);
    let segs = ((std::f32::consts::PI / (2.0 * tol / r).sqrt()).ceil() as usize).clamp(16, 96);

    centers
        .iter()
        .map(|&(cx, cy)| {
            (0..segs)
                .map(|i| {
                    let a = (i as f32) * std::f32::consts::TAU / (segs as f32);
                    Vec2::new(cx + r * a.cos(), cy + r * a.sin())
                })
                .collect()
        })
        .collect()
}

fn collect_usvg_group(group: &usvg::Group, tolerance: f32, out: &mut Vec<Contour>) {
    for node in group.children() {
        match node {
            usvg::Node::Group(g) => collect_usvg_group(g, tolerance, out),
            usvg::Node::Path(path) => {
                if !path.is_visible() {
                    continue;
                }
                let abs_ts = path.abs_transform();
                let mut builder = Path::builder();
                let mut has_open = false;

                for seg in path.data().segments() {
                    match seg {
                        usvg::tiny_skia_path::PathSegment::MoveTo(p) => {
                            if has_open {
                                builder.end(true);
                            }
                            let mut pt = p;
                            abs_ts.map_point(&mut pt);
                            // Flip Y so SVG Y-down becomes face-local Y-up.
                            builder.begin(Point2D::new(pt.x, -pt.y));
                            has_open = true;
                        }
                        usvg::tiny_skia_path::PathSegment::LineTo(p) => {
                            if has_open {
                                let mut pt = p;
                                abs_ts.map_point(&mut pt);
                                builder.line_to(Point2D::new(pt.x, -pt.y));
                            }
                        }
                        usvg::tiny_skia_path::PathSegment::QuadTo(p1, p2) => {
                            if has_open {
                                let (mut q1, mut q2) = (p1, p2);
                                abs_ts.map_point(&mut q1);
                                abs_ts.map_point(&mut q2);
                                builder.quadratic_bezier_to(
                                    Point2D::new(q1.x, -q1.y),
                                    Point2D::new(q2.x, -q2.y),
                                );
                            }
                        }
                        usvg::tiny_skia_path::PathSegment::CubicTo(p1, p2, p3) => {
                            if has_open {
                                let (mut c1, mut c2, mut c3) = (p1, p2, p3);
                                abs_ts.map_point(&mut c1);
                                abs_ts.map_point(&mut c2);
                                abs_ts.map_point(&mut c3);
                                builder.cubic_bezier_to(
                                    Point2D::new(c1.x, -c1.y),
                                    Point2D::new(c2.x, -c2.y),
                                    Point2D::new(c3.x, -c3.y),
                                );
                            }
                        }
                        usvg::tiny_skia_path::PathSegment::Close => {
                            if has_open {
                                builder.end(true);
                                has_open = false;
                            }
                        }
                    }
                }
                if has_open {
                    builder.end(true);
                }

                let lyon_path = builder.build();
                // Scale tolerance appropriately for raw SVG coordinate space.
                let bb = path.bounding_box();
                let diag = (bb.width().hypot(bb.height())).max(1.0);
                let svg_tol = (tolerance * diag).max(0.05);
                extract_flattened_contours(&lyon_path, svg_tol, out);
            }
            _ => {}
        }
    }
}

fn extract_flattened_contours(path: &Path, tolerance: f32, out: &mut Vec<Contour>) {
    use lyon_path::Event;

    let mut current: Vec<Vec2> = Vec::new();
    for event in path.iter().flattened(tolerance.max(1e-4)) {
        match event {
            Event::Begin { at } => {
                current.clear();
                current.push(Vec2::new(at.x, at.y));
            }
            Event::Line { to, .. } => {
                let p = Vec2::new(to.x, to.y);
                if current
                    .last()
                    .map_or(true, |last| last.distance_squared(p) > 1e-10)
                {
                    current.push(p);
                }
            }
            Event::End { .. } => {
                // Remove duplicate closing point if identical to first.
                if current.len() >= 2 && current.first().unwrap().distance_squared(*current.last().unwrap()) < 1e-10 {
                    current.pop();
                }
                if current.len() >= 3 && signed_area(&current).abs() > 1e-10 {
                    out.push(std::mem::take(&mut current));
                }
                current.clear();
            }
            _ => {}
        }
    }
}

/// Center contours at origin and scale so max(width, height) == 1.0.
fn normalize_contours(mut contours: Vec<Contour>) -> Vec<Contour> {
    let Some((min, max)) = contours_bounds(&contours) else {
        return contours;
    };
    let center = (min + max) * 0.5;
    let extent = (max.x - min.x).max(max.y - min.y).max(1e-6);
    let inv = 1.0 / extent;

    for contour in &mut contours {
        for p in contour {
            *p = (*p - center) * inv;
        }
    }
    contours
}

pub fn contours_bounds(contours: &[Contour]) -> Option<(Vec2, Vec2)> {
    let mut min = Vec2::splat(f32::MAX);
    let mut max = Vec2::splat(f32::MIN);
    let mut any = false;
    for c in contours {
        for &p in c {
            min = min.min(p);
            max = max.max(p);
            any = true;
        }
    }
    any.then_some((min, max))
}

/// Signed area of a 2D polygon: positive = CCW, negative = CW.
pub fn signed_area(pts: &[Vec2]) -> f32 {
    let n = pts.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        sum += a.x * b.y - b.x * a.y;
    }
    0.5 * sum
}

/// Ray-casting point-in-polygon test.
pub fn point_in_polygon(p: Vec2, poly: &[Vec2]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let pi = poly[i];
        let pj = poly[j];
        let intersects = ((pi.y > p.y) != (pj.y > p.y))
            && (p.x < (pj.x - pi.x) * (p.y - pi.y) / (pj.y - pi.y + 1e-12) + pi.x);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Normalize contour orientations using even-odd nesting depth:
/// - Even depth (outer solid boundary): CCW (signed_area > 0)
/// - Odd depth (inner hole / island): CW (signed_area < 0)
pub fn normalize_winding_by_nesting(contours: &mut [Contour]) {
    let n = contours.len();
    let mut depths = vec![0usize; n];
    for i in 0..n {
        if contours[i].is_empty() {
            continue;
        }
        let sample = contours[i][0];
        let mut depth = 0usize;
        for j in 0..n {
            if i == j {
                continue;
            }
            if point_in_polygon(sample, &contours[j]) {
                depth += 1;
            }
        }
        depths[i] = depth;
    }

    for (i, c) in contours.iter_mut().enumerate() {
        let area = signed_area(c);
        let should_be_ccw = depths[i] % 2 == 0;
        if (should_be_ccw && area < 0.0) || (!should_be_ccw && area > 0.0) {
            c.reverse();
        }
    }
}

/// Clip a 2D polygon against a CCW convex clip polygon (Sutherland-Hodgman).
pub fn clip_polygon_to_convex(subject: &[Vec2], clip_ccw: &[Vec2]) -> Contour {
    let mut output = subject.to_vec();
    let m = clip_ccw.len();
    for i in 0..m {
        if output.is_empty() {
            break;
        }
        let a = clip_ccw[i];
        let b = clip_ccw[(i + 1) % m];
        let edge = b - a;

        let is_inside = |p: Vec2| -> bool { edge.x * (p.y - a.y) - edge.y * (p.x - a.x) >= 0.0 };

        let intersect = |p1: Vec2, p2: Vec2| -> Vec2 {
            let d = p2 - p1;
            let denom = edge.x * d.y - edge.y * d.x;
            if denom.abs() < 1e-10 {
                return p1;
            }
            let t = (edge.x * (a.y - p1.y) - edge.y * (a.x - p1.x)) / denom;
            p1 + d * t.clamp(0.0, 1.0)
        };

        let input = std::mem::take(&mut output);
        let mut prev = *input.last().unwrap();
        let mut prev_in = is_inside(prev);

        for curr in input {
            let curr_in = is_inside(curr);
            if curr_in {
                if !prev_in {
                    output.push(intersect(prev, curr));
                }
                output.push(curr);
            } else if prev_in {
                output.push(intersect(prev, curr));
            }
            prev = curr;
            prev_in = curr_in;
        }
    }
    // Clean consecutive duplicates
    let mut cleaned: Vec<Vec2> = Vec::with_capacity(output.len());
    for p in output {
        if cleaned
            .last()
            .map_or(true, |last| last.distance_squared(p) > 1e-10)
        {
            cleaned.push(p);
        }
    }
    if cleaned.len() >= 2 && cleaned.first().unwrap().distance_squared(*cleaned.last().unwrap()) < 1e-10 {
        cleaned.pop();
    }
    cleaned
}

struct TtfPathBuilder {
    builder: lyon_path::path::Builder,
    offset_x: f32,
    scale: f32,
    is_open: bool,
}

impl TtfPathBuilder {
    fn new(offset_x: f32, scale: f32) -> Self {
        Self {
            builder: Path::builder(),
            offset_x,
            scale,
            is_open: false,
        }
    }

    #[inline]
    fn pt(&self, x: f32, y: f32) -> Point2D<f32, lyon_path::geom::euclid::UnknownUnit> {
        Point2D::new(self.offset_x + x * self.scale, y * self.scale)
    }

    fn finish(mut self) -> Path {
        if self.is_open {
            self.builder.end(true);
        }
        self.builder.build()
    }
}

impl OutlineBuilder for TtfPathBuilder {
    fn move_to(&mut self, x: f32, y: f32) {
        if self.is_open {
            self.builder.end(true);
        }
        self.builder.begin(self.pt(x, y));
        self.is_open = true;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        if self.is_open {
            self.builder.line_to(self.pt(x, y));
        }
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        if self.is_open {
            self.builder
                .quadratic_bezier_to(self.pt(x1, y1), self.pt(x, y));
        }
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        if self.is_open {
            self.builder
                .cubic_bezier_to(self.pt(x1, y1), self.pt(x2, y2), self.pt(x, y));
        }
    }

    fn close(&mut self) {
        if self.is_open {
            self.builder.end(true);
            self.is_open = false;
        }
    }
}
