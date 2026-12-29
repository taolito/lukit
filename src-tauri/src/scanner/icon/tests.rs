use super::image_util::{downscale_png_if_needed, expand_windows_env_vars};

#[test]
fn test_expand_windows_env_vars() {
    std::env::set_var("LUKIT_TEST_DIR", r"C:\Program Files");
    assert_eq!(
        expand_windows_env_vars(r"%LUKIT_TEST_DIR%\Google\Chrome\chrome.exe"),
        r"C:\Program Files\Google\Chrome\chrome.exe"
    );
    assert_eq!(
        expand_windows_env_vars(r"C:\NoVars\app.exe"),
        r"C:\NoVars\app.exe"
    );
}

#[test]
fn test_downscale_large_png_reduces_dimensions() {
    let mut big = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut big, 128, 128);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        let mut data = vec![0u8; 128 * 128 * 4];
        let mut state: u32 = 0x1234_5678;
        for b in data.iter_mut() {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            *b = (state & 0xFF) as u8;
        }
        w.write_image_data(&data).unwrap();
    }
    let small = downscale_png_if_needed(big.clone(), 64);
    assert!(small.len() < big.len());
    let dec = png::Decoder::new(std::io::Cursor::new(&small));
    let reader = dec.read_info().unwrap();
    assert_eq!(reader.info().width, 64);
    assert_eq!(reader.info().height, 64);
}
