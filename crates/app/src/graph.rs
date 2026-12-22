//! Painting one row of the commit graph.

use gpui_kit::{
    App, Bounds, Hsla, IntoElement, PathBuilder, Pixels, Styled as _, Window, canvas, fill, hsla,
    point, px, size,
};
use miru_graph::{GraphRow, Half};

pub const PALETTE_SIZE: u8 = 10;
pub const ROW_HEIGHT: f32 = 30.;
pub const LANE_WIDTH: f32 = 16.;
const GRAPH_PADDING: f32 = 10.;
const NODE_RADIUS: f32 = 5.5;
const LINE_WIDTH: f32 = 2.;
/// The graph column never grows past this many lanes; wider rows are clipped.
pub const MAX_VISIBLE_LANES: u16 = 12;

/// Branch colours, chosen to stay distinct on dark and light backgrounds.
pub fn lane_color(index: u8) -> Hsla {
    const HUES: [f32; PALETTE_SIZE as usize] = [
        200., // sky
        330., // pink
        45.,  // amber
        140., // green
        265., // violet
        15.,  // orange
        175., // teal
        295., // magenta
        95.,  // lime
        230., // indigo
    ];
    hsla(HUES[(index % PALETTE_SIZE) as usize] / 360., 0.75, 0.58, 1.)
}

pub fn graph_width(max_lanes: u16) -> Pixels {
    px(GRAPH_PADDING * 2. + LANE_WIDTH * max_lanes.clamp(1, MAX_VISIBLE_LANES) as f32)
}

pub struct NodeStyle {
    /// Fill behind the node, so lines don't show through hollow nodes.
    pub background: Hsla,
    pub is_head: bool,
}

/// An element that paints `row`'s lines and node in its bounds.
pub fn graph_cell(row: GraphRow, style: NodeStyle, width: Pixels) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx: &mut App| paint_row(&row, &style, bounds, window),
    )
    .w(width)
    .h_full()
    .flex_none()
}

fn lane_x(bounds: &Bounds<Pixels>, lane: u16) -> Pixels {
    bounds.origin.x + px(GRAPH_PADDING + LANE_WIDTH * lane as f32 + LANE_WIDTH / 2.)
}

fn paint_row(row: &GraphRow, style: &NodeStyle, bounds: Bounds<Pixels>, window: &mut Window) {
    let top = bounds.origin.y;
    let bottom = bounds.origin.y + bounds.size.height;
    let middle = top + bounds.size.height / 2.;
    let right = bounds.origin.x + bounds.size.width;

    for segment in &row.segments {
        let (y0, y1) = match segment.half {
            Half::Upper => (top, middle),
            Half::Lower => (middle, bottom),
        };
        let x0 = lane_x(&bounds, segment.from);
        let x1 = lane_x(&bounds, segment.to);
        if x0 > right && x1 > right {
            continue;
        }
        let mut builder = PathBuilder::stroke(px(LINE_WIDTH));
        builder.move_to(point(x0, y0));
        if segment.from == segment.to {
            builder.line_to(point(x1, y1));
        } else {
            // A smooth S-bend between lanes, flat at both ends so it meets
            // the straight lines above and below without a kink.
            let mid_y = y0 + (y1 - y0) / 2.;
            builder.cubic_bezier_to(point(x1, y1), point(x0, mid_y), point(x1, mid_y));
        }
        if let Ok(path) = builder.build() {
            window.paint_path(path, lane_color(segment.color));
        }
    }

    let cx = lane_x(&bounds, row.lane);
    if cx > right {
        return;
    }
    let color = lane_color(row.color);
    let radius = if style.is_head {
        NODE_RADIUS + 1.5
    } else {
        NODE_RADIUS
    };
    let node = Bounds::new(
        point(cx - px(radius), middle - px(radius)),
        size(px(radius * 2.), px(radius * 2.)),
    );
    if row.is_merge && !style.is_head {
        // Merges: a small solid dot, like GitKraken.
        let r = radius * 0.65;
        let dot = Bounds::new(
            point(cx - px(r), middle - px(r)),
            size(px(r * 2.), px(r * 2.)),
        );
        window.paint_quad(fill(dot, color).corner_radii(px(r)));
    } else if style.is_head {
        // HEAD: a ring with a hollow centre.
        window.paint_quad(fill(node, color).corner_radii(px(radius)));
        let inner = radius - 2.5;
        let hole = Bounds::new(
            point(cx - px(inner), middle - px(inner)),
            size(px(inner * 2.), px(inner * 2.)),
        );
        window.paint_quad(fill(hole, style.background).corner_radii(px(inner)));
    } else {
        window.paint_quad(fill(node, color).corner_radii(px(radius)));
    }
}

/// The node of the WIP row: a dashed hollow circle in HEAD's lane.
pub fn wip_cell(lane: u16, color: Hsla, width: Pixels) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx: &mut App| {
            let cx = lane_x(&bounds, lane);
            let middle = bounds.origin.y + bounds.size.height / 2.;
            let r = px(NODE_RADIUS);
            // Dashed line down to the history below.
            let mut line = PathBuilder::stroke(px(LINE_WIDTH)).dash_array(&[px(3.), px(3.)]);
            line.move_to(point(cx, middle + r));
            line.line_to(point(cx, bounds.origin.y + bounds.size.height));
            if let Ok(path) = line.build() {
                window.paint_path(path, color);
            }
            let mut circle = PathBuilder::stroke(px(LINE_WIDTH)).dash_array(&[px(2.5), px(2.)]);
            let segments = 16;
            for i in 0..=segments {
                let angle = std::f32::consts::TAU * i as f32 / segments as f32;
                let p = point(cx + r * angle.cos(), middle + r * angle.sin());
                if i == 0 {
                    circle.move_to(p);
                } else {
                    circle.line_to(p);
                }
            }
            if let Ok(path) = circle.build() {
                window.paint_path(path, color);
            }
        },
    )
    .w(width)
    .h_full()
    .flex_none()
}
