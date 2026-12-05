//! Minimal English / Vietnamese UI translation. English text is the key; the
//! active language is a process-wide setting so any panel can call [`tr`].

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    En,
    Vi,
}

static LANG: AtomicU8 = AtomicU8::new(0);

pub fn lang() -> Lang {
    if LANG.load(Ordering::Relaxed) == 1 {
        Lang::Vi
    } else {
        Lang::En
    }
}

pub fn set_lang(lang: Lang) {
    LANG.store((lang == Lang::Vi) as u8, Ordering::Relaxed);
}

pub fn toggle_lang() {
    set_lang(match lang() {
        Lang::En => Lang::Vi,
        Lang::Vi => Lang::En,
    });
}

/// Translates a static UI string; unknown strings fall back to English.
pub fn tr(text: &'static str) -> &'static str {
    if lang() == Lang::En {
        return text;
    }
    vi(text).unwrap_or(text)
}

fn vi(text: &str) -> Option<&'static str> {
    Some(match text {
        "Add Files" => "Thêm ảnh",
        "Add Files…" => "Thêm ảnh…",
        "Actual size (1)" => "Kích thước thật (1)",
        "Analyse the histogram and balance this photo" => {
            "Phân tích histogram và tự cân bằng ảnh này"
        }
        "Apply the current photo's settings to all selected photos" => {
            "Áp dụng chỉnh sửa của ảnh hiện tại cho các ảnh đã chọn"
        }
        "As Shot" => "Như lúc chụp",
        "Auto Balance" => "Tự cân bằng",
        "Auto balance applied" => "Đã tự cân bằng",
        "Auto parallel photos" => "Tự chọn số ảnh song song",
        "Auto threads" => "Tự chọn số luồng",
        "Back to the camera white balance" => "Về cân bằng trắng của máy ảnh",
        "BEFORE" => "TRƯỚC",
        "Before" => "Trước",
        "Cancel" => "Hủy",
        "Cancelling…" => "Đang hủy…",
        "checking…" => "đang kiểm tra…",
        "Choose folder…" => "Chọn thư mục…",
        "Clear" => "Bỏ chọn",
        "Clear library…" => "Xóa thư viện…",
        "Close" => "Đóng",
        "Copied settings" => "Đã sao chép chỉnh sửa",
        "Copy" => "Sao chép",
        "current photo is in selection" => "ảnh hiện tại nằm trong vùng chọn",
        "Deselect unsupported" => "Bỏ chọn ảnh không hỗ trợ",
        "Destination" => "Nơi lưu",
        "Develop" => "Chỉnh sửa",
        "Dismiss" => "Ẩn",
        "Existing files" => "Nếu tệp đã tồn tại",
        "Export" => "Xuất",
        "Export again" => "Xuất lại",
        "Export settings reset" => "Đã đặt lại cài đặt xuất",
        "Export settings…" => "Cài đặt xuất…",
        "Export with the current settings" => "Xuất với cài đặt hiện tại",
        "Fit" => "Vừa khung",
        "Fit to view (F)" => "Vừa khung nhìn (F)",
        "Format" => "Định dạng",
        "Histogram (RGB)" => "Histogram (RGB)",
        "Images are never enlarged." => "Ảnh không bao giờ bị phóng to.",
        "Keep full chroma resolution. Larger files, best colour detail." => {
            "Giữ độ phân giải màu đầy đủ. Tệp lớn hơn, chi tiết màu tốt nhất."
        }
        "Keyboard shortcuts" => "Phím tắt",
        "Library" => "Thư viện",
        "Library cleared" => "Đã xóa thư viện",
        "Light" => "Ánh sáng",
        "Loading full preview…" => "Đang tải bản xem trước đầy đủ…",
        "Long edge" => "Cạnh dài",
        "Metadata" => "Siêu dữ liệu",
        "More parallel photos use more RAM. Full-size exports default to 2." => {
            "Càng nhiều ảnh song song càng tốn RAM. Xuất cỡ gốc mặc định là 2."
        }
        "Next (→)" => "Tiếp (→)",
        "No photo selected" => "Chưa chọn ảnh",
        "No photo selected." => "Chưa chọn ảnh.",
        "No photos match this filter." => "Không có ảnh khớp bộ lọc.",
        "Off exports one photo at a time on a single CPU thread." => {
            "Tắt: xuất từng ảnh một trên một luồng CPU."
        }
        "Open a folder of RAW files and export the whole batch in a few clicks." => {
            "Mở thư mục ảnh RAW và xuất cả loạt chỉ với vài cú nhấp."
        }
        "Open export settings" => "Mở cài đặt xuất",
        "Open Folder" => "Mở thư mục",
        "Open in Develop" => "Mở trong Chỉnh sửa",
        "Open in Library" => "Mở trong Thư viện",
        "Open Library" => "Mở Thư viện",
        "Original" => "Gốc",
        "Overwrite" => "Ghi đè",
        "Performance" => "Hiệu năng",
        "photos at once" => "ảnh cùng lúc",
        "Pick a photo in Library to develop it." => "Chọn một ảnh trong Thư viện để chỉnh sửa.",
        "Preserve EXIF" => "Giữ EXIF",
        "Preview failed to load" => "Không tải được bản xem trước",
        "Previous (←)" => "Trước (←)",
        "Quality" => "Chất lượng",
        "Quick export" => "Xuất nhanh",
        "Redo (Ctrl+Shift+Z)" => "Làm lại (Ctrl+Shift+Z)",
        "Reset" => "Đặt lại",
        "Reset photo" => "Đã đặt lại ảnh",
        "Reset settings" => "Đặt lại cài đặt",
        "Same folder as each source file" => "Cùng thư mục với từng tệp gốc",
        "Select all supported" => "Chọn tất cả ảnh hỗ trợ",
        "Select at least one supported photo" => "Chọn ít nhất một ảnh được hỗ trợ",
        "Select supported" => "Chọn ảnh hỗ trợ",
        "Show all" => "Hiện tất cả",
        "Size" => "Kích thước",
        "Skip" => "Bỏ qua",
        "Start the batch export with these settings" => "Bắt đầu xuất loạt với các cài đặt này",
        "Temp" => "Nhiệt độ màu",
        "Tint" => "Sắc thái",
        "Exposure (EV)" => "Phơi sáng (EV)",
        "Contrast" => "Tương phản",
        "Highlights" => "Vùng sáng",
        "Shadows" => "Vùng tối",
        "Whites" => "Điểm trắng",
        "Blacks" => "Điểm đen",
        "Color" => "Màu sắc",
        "Vibrance" => "Độ rực rỡ",
        "Saturation" => "Độ bão hòa",
        "Presets" => "Bộ màu nhanh",
        "Vivid" => "Sống động",
        "Portrait" => "Chân dung",
        "B&W" => "Đen trắng",
        "Low-light" => "Thiếu sáng",
        "Split" => "Chia đôi",
        "Split Before / After comparison" => "Chia đôi so sánh Trước / Sau",
        "Reset this slider" => "Đặt lại thanh trượt này",
        "threads" => "luồng",
        "Tick photos to export" => "Tích chọn ảnh để xuất",
        "TIFF export currently writes pixels only." => "Xuất TIFF hiện chỉ ghi điểm ảnh.",
        "Tip: drag a folder or RAW files anywhere in this window." => {
            "Mẹo: kéo thư mục hoặc ảnh RAW vào bất kỳ đâu trong cửa sổ."
        }
        "Toggle Before view (B) — hold Space to peek" => {
            "Bật/tắt xem Trước (B) — giữ Space để xem nhanh"
        }
        "Undo" => "Hoàn tác",
        "Redo" => "Làm lại",
        "Undo (Ctrl+Z)" => "Hoàn tác (Ctrl+Z)",
        "UNSUPPORTED" => "KHÔNG HỖ TRỢ",
        "Use multiple CPU cores" => "Dùng nhiều nhân CPU",
        "White balance" => "Cân bằng trắng",
        "Show in Explorer" => "Hiện trong Explorer",
        "Show in Finder" => "Hiện trong Finder",
        "Show in file manager" => "Hiện trong trình quản lý tệp",
        "This RAW file cannot be decoded" => "Không thể giải mã tệp RAW này",
        "Drop RAW files to add" => "Thả tệp RAW để thêm",
        "Folders are scanned for supported RAW files" => "Thư mục sẽ được quét tìm tệp RAW hỗ trợ",
        "Tips: click a tile to toggle export selection, double-click to develop." => {
            "Mẹo: nhấp vào ảnh để chọn xuất, nhấp đúp để chỉnh sửa."
        }
        "Clear library?" => "Xóa thư viện?",
        "Reset selected photos?" => "Đặt lại các ảnh đã chọn?",
        "Clear library" => "Xóa thư viện",
        "Reset selected" => "Đặt lại ảnh đã chọn",
        "Loading preview…" => "Đang tải bản xem trước…",
        // Shortcut descriptions
        "Open folder" => "Mở thư mục",
        "Open Export panel" => "Mở bảng Xuất",
        "Quick export with current settings" => "Xuất nhanh với cài đặt hiện tại",
        "Select all" => "Chọn tất cả",
        "Clear selection" => "Bỏ chọn tất cả",
        "Toggle Library / Develop" => "Chuyển Thư viện / Chỉnh sửa",
        "Open selected photo in Develop" => "Mở ảnh đang chọn để chỉnh sửa",
        "Toggle selection (Library) / hold Before (Develop)" => {
            "Chọn/bỏ chọn (Thư viện) / giữ để xem Trước (Chỉnh sửa)"
        }
        "Previous / next photo in Develop" => "Ảnh trước / sau trong Chỉnh sửa",
        "Fit / actual size" => "Vừa khung / kích thước thật",
        "Toggle Before view" => "Bật/tắt xem Trước",
        "Copy / paste edit settings" => "Sao chép / dán chỉnh sửa",
        "Undo / redo" => "Hoàn tác / làm lại",
        "Show this help" => "Hiện trợ giúp này",
        "Back to Library / close dialog" => "Về Thư viện / đóng hộp thoại",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vietnamese_table_translates_known_strings_only() {
        assert_eq!(vi("Cancel"), Some("Hủy"));
        assert_eq!(vi("not in the table"), None);
        assert_eq!(tr("not in the table"), "not in the table");
    }
}
