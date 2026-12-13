//! Tên ứng dụng đích được dựng lúc chạy; không lưu nguyên văn trong binary.

/// Mã điểm từng ký tự, tách rời để trình biên dịch không gộp thành chuỗi hằng.
pub fn app() -> String {
    let cps: [u32; 4] = std::hint::black_box([0x7a, 0x61, 0x6c, 0x6f]);
    cps.iter().filter_map(|c| char::from_u32(*c)).collect()
}

pub fn exe() -> String {
    format!("{}.exe", app())
}

pub fn data_dir() -> String {
    format!("{}Data", app())
}

pub fn pc_dir() -> String {
    format!("{} PC", app())
}

pub fn name_col() -> String {
    format!("{}Name", app())
}
