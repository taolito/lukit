mod inspect;
mod types;
mod uia_drill;
mod win32;

pub(in crate::plugin::gateway) use inspect::inspect_element_at;
#[cfg(target_os = "windows")]
pub(super) use inspect::inspect_element_at_with_uia;
pub(in crate::plugin::gateway) use types::{
    dedup_candidate_rects, DesktopWindowInfo, ElementCandidateRect, ElementRectInfo,
    InspectElementOptions,
};
pub(super) use types::{
    detect_document_origin_offset, infer_vertical_list_row_at_point, role_specificity,
};
#[cfg(target_os = "windows")]
pub(super) use uia_drill::WarmUiaContext;
pub(in crate::plugin::gateway) use win32::list_desktop_windows;
#[cfg(target_os = "windows")]
pub(super) use win32::{
    win_dpi_ratio_for_hwnd, win_is_cloaked, win_read_class_name, win_read_process_name,
    win_read_window_text, win_visible_rect,
};

#[cfg(test)]
mod tests {
    use super::types::clip_rect_to_viewport;
    use super::*;
    use crate::window;

    fn r(x: i32, y: i32, width: u32, height: u32) -> window::DisplayRect {
        window::DisplayRect { x, y, width, height }
    }

    #[test]
    fn test_clip_rect_to_viewport() {
        let vp = r(100, 100, 500, 400);
        assert_eq!(clip_rect_to_viewport(r(50, 120, 200, 100), vp), Some(r(100, 120, 150, 100)));
        assert_eq!(clip_rect_to_viewport(r(700, 120, 100, 50), vp), None);
    }

    #[test]
    fn test_dedup_candidate_rects_excludes_hit_and_duplicates() {
        let hit = r(10, 10, 100, 30);
        let items = vec![
            ElementCandidateRect { bounds: hit, role: Some("text".into()), control_type_id: None, depth_offset: 0 },
            ElementCandidateRect { bounds: r(10, 40, 100, 30), role: Some("listItem".into()), control_type_id: Some(50007), depth_offset: 0 },
            ElementCandidateRect { bounds: r(10, 40, 100, 30), role: Some("listItem".into()), control_type_id: Some(50007), depth_offset: 0 },
            ElementCandidateRect { bounds: r(10, 70, 100, 30), role: Some("listItem".into()), control_type_id: Some(50007), depth_offset: 0 },
        ];
        let out = dedup_candidate_rects(items, Some(hit), 10);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].bounds, r(10, 40, 100, 30));
        assert_eq!(out[1].bounds, r(10, 70, 100, 30));
    }

    #[test]
    fn test_inspect_element_options_clamps_bounds() {
        let opts = InspectElementOptions {
            include_ancestors: true,
            include_siblings: true,
            max_ancestors: Some(999),
            max_siblings: Some(0),
            max_depth: Some(2),
            time_budget_ms: Some(9999),
        };
        assert_eq!(opts.resolved_max_ancestors(), 64);
        assert_eq!(opts.resolved_max_siblings(), 1);
        assert_eq!(opts.resolved_max_depth(), 4);
        assert_eq!(opts.resolved_time_budget_ms(), 250);
    }

    #[test]
    fn test_infer_vertical_list_row_at_blank_area() {
        let container = r(0, 100, 260, 400);
        let children = vec![
            ElementCandidateRect { bounds: r(12, 110, 120, 28), role: Some("hyperlink".into()), control_type_id: Some(50005), depth_offset: 0 },
            ElementCandidateRect { bounds: r(12, 146, 150, 28), role: Some("hyperlink".into()), control_type_id: Some(50005), depth_offset: 0 },
            ElementCandidateRect { bounds: r(12, 182, 95, 28), role: Some("hyperlink".into()), control_type_id: Some(50005), depth_offset: 0 },
        ];
        let (row, sibs) =
            infer_vertical_list_row_at_point(container, "group", &children, 210, 160)
                .expect("should infer list row band on blank area");
        assert_eq!(row, r(12, 146, 236, 28));
        assert_eq!(sibs.len(), 2);
        assert!(infer_vertical_list_row_at_point(r(0, 100, 1200, 800), "group", &children, 900, 160).is_none());
    }

    #[test]
    fn test_detect_document_origin_offset_mixed_dpi() {
        let pane = r(-2560, 100, 2560, 1280);
        let doc = r(-4088, 160, 2550, 1275);
        assert_eq!(detect_document_origin_offset(doc, pane, Some(1.6)), (1533, -60));

        let narrow_doc = r(-4088, 160, 1600, 1275);
        assert_eq!(detect_document_origin_offset(narrow_doc, pane, Some(1.6)), (1533, -60));

        let primary_pane = r(0, 100, 2880, 1604);
        let primary_doc = r(5, 100, 2870, 1600);
        assert_eq!(detect_document_origin_offset(primary_doc, primary_pane, None), (0, 0));

        let right_pane = r(2880, 100, 2560, 1280);
        let right_doc = r(4616, 160, 2550, 1275);
        assert_eq!(detect_document_origin_offset(right_doc, right_pane, Some(1.6)), (-1731, -60));
    }
}
