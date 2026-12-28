//! Windows 剪贴板的格式转换：纯计算，在 Mac 上也能测。
//!
//! 读进来的数据是别的程序放的，长度、位置、尺寸都不可信。

use ms_platform::{ClipboardContent, html_to_text};
use tracing::warn;

/// 解码后超过这个大小的图片不转。
const MAX_IMAGE_BYTES: u64 = 256 << 20;

/// 图片转换失败的原因。
#[derive(Debug, thiserror::Error)]
pub enum ImageError {
    #[error("位图损坏，或是不支持的格式")]
    BadDib,
    #[error("图片太大")]
    TooLarge,
    #[error("PNG 解不开：{0}")]
    Decode(#[from] png::DecodingError),
    #[error("PNG 写不出：{0}")]
    Encode(#[from] png::EncodingError),
}

/// 剪贴板里的一种数据格式。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Format {
    Png,
    Dib,
    Html,
    Text,
}

/// 一份内容要写成的各种格式。粘贴的软件常取第一个认识的，所以信息多的在前。
pub fn encode(content: &ClipboardContent) -> Vec<(Format, Vec<u8>)> {
    match content {
        ClipboardContent::Text(text) => vec![(Format::Text, text_to_utf16(text))],
        ClipboardContent::Html(html) => vec![
            (Format::Html, html_to_cf(html)),
            (Format::Text, text_to_utf16(&html_to_text(html))),
        ],
        ClipboardContent::Png(png) => {
            let dib = png_to_dib(png).inspect_err(|error| {
                warn!("图片（{} 字节）转不成位图，只写 PNG：{error}", png.len())
            });
            let dib = dib.ok().map(|dib| (Format::Dib, dib));
            std::iter::once((Format::Png, png.clone()))
                .chain(dib)
                .collect()
        }
    }
}

/// 剪贴板里没有现成的 PNG 时，从别的格式里依次找第一种能用的。
pub fn decode_without_png(
    dib: Option<Vec<u8>>,
    html: Option<Vec<u8>>,
    text: Option<Vec<u8>>,
) -> Option<ClipboardContent> {
    let png = dib.and_then(|dib| {
        dib_to_png(&dib)
            .inspect_err(|error| warn!("位图（{} 字节）转不成 PNG：{error}", dib.len()))
            .ok()
    });
    let html = html.and_then(|data| html_from_cf(&data));
    let html = html.filter(|html| !html.is_empty());
    let text = text.map(|data| text_from_utf16(&data));
    let text = text.filter(|text| !text.is_empty());
    png.map(ClipboardContent::Png)
        .or(html.map(ClipboardContent::Html))
        .or(text.map(ClipboardContent::Text))
}

/// `CF_UNICODETEXT` 的数据，以 NUL 结尾。
pub fn text_to_utf16(text: &str) -> Vec<u8> {
    utf16_bytes(text.encode_utf16().chain([0]))
}

/// 读到第一个 NUL 为止：剪贴板给的内存常比文字长。
pub fn text_from_utf16(data: &[u8]) -> String {
    let (units, _) = data.as_chunks();
    let units = units.iter().map(|unit| u16::from_le_bytes(*unit));
    char::decode_utf16(units.take_while(|unit| *unit != 0))
        .map(|decoded| decoded.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// `CF_HDROP` 的数据：`DROPFILES` 头，加上以 NUL 结尾的各条宽字符路径，最后再多一个 NUL。
pub fn dropfiles(paths: impl IntoIterator<Item = impl IntoIterator<Item = u16>>) -> Vec<u8> {
    // 依次是：路径从第几个字节开始、落点的两个坐标、落点是否在窗口边框上、是否宽字符。
    let mut data = u32_bytes([20, 0, 0, 0, 1]);
    let list = paths
        .into_iter()
        .flat_map(|path| path.into_iter().chain([0]));
    data.extend(utf16_bytes(list.chain([0])));
    data
}

/// 把 HTML 片段包成 `HTML Format` 的数据。
pub fn html_to_cf(fragment: &str) -> Vec<u8> {
    const BEFORE: &str = "<html><body><!--StartFragment-->";
    const AFTER: &str = "<!--EndFragment--></body></html>";
    // 数字都补到 10 位，头的长度才不会随位置变。
    let header = |html: usize, start: usize, end: usize, html_end: usize| {
        format!(
            "Version:0.9\r\nStartHTML:{html:010}\r\nEndHTML:{html_end:010}\r\n\
             StartFragment:{start:010}\r\nEndFragment:{end:010}\r\n"
        )
    };
    let html = header(0, 0, 0, 0).len();
    let start = html + BEFORE.len();
    let end = start + fragment.len();
    let header = header(html, start, end, end + AFTER.len());
    // 有的软件当成 C 字符串读，末尾要有 NUL。
    format!("{header}{BEFORE}{fragment}{AFTER}\0").into_bytes()
}

/// 从 `HTML Format` 的数据里取出片段；位置不合理就当没有 HTML。
pub fn html_from_cf(data: &[u8]) -> Option<String> {
    let header_len = data.iter().position(|byte| *byte == b'<')?;
    let header = String::from_utf8_lossy(data.get(..header_len)?);
    let position = |name: &str| -> Option<usize> {
        let mut lines = header.split(['\r', '\n']);
        lines.find_map(|line| line.strip_prefix(name)?.trim().parse().ok())
    };
    let start = position("StartFragment:").filter(|start| *start >= header_len)?;
    let fragment = data.get(start..position("EndFragment:")?)?;
    Some(std::str::from_utf8(fragment).ok()?.to_owned())
}

/// 把 `CF_DIB` 的数据转成 PNG。
pub fn dib_to_png(dib: &[u8]) -> Result<Vec<u8>, ImageError> {
    let (width, height, rgba) = dib_to_rgba(dib).ok_or(ImageError::BadDib)?;
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    // 剪贴板里常有整屏截图，压得小不如压得快。
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&rgba)?;
    writer.finish()?;
    Ok(png)
}

/// 取出宽、高和从上往下排的 RGBA。
fn dib_to_rgba(dib: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let width = u32_at(dib, 4)?;
    let signed_height = u32_at(dib, 8)?.cast_signed();
    let height = signed_height.unsigned_abs();
    let bytes_per_pixel = match u32_at(dib, 12)? >> 16 {
        24 => 3,
        32 => 4,
        _ => return None,
    };
    let (masks, palette_start) = read_masks(dib)?;
    // 24 位、32 位的图也可以带一份只供参考的调色板。
    let palette_len = u32_at(dib, 32)?.checked_mul(4)?;
    let start = to_usize(palette_start.checked_add(palette_len)?)?;

    // 尺寸要先和实际的数据核对，才能按它申请内存。
    let row_len = to_usize(width)?.checked_mul(bytes_per_pixel)?;
    let stride = row_len.checked_next_multiple_of(4)?;
    let len = stride
        .checked_mul(to_usize(height)?)
        .filter(|len| *len > 0)?;
    let mut rows: Vec<_> = dib.get(start..)?.get(..len)?.chunks_exact(stride).collect();
    if signed_height > 0 {
        rows.reverse();
    }
    let rows = rows.iter().filter_map(|row| row.get(..row_len));
    let pixels = rows.flat_map(|row| row.chunks_exact(bytes_per_pixel));
    Some((width, height, pixels_to_rgba(pixels, masks)))
}

/// 红、绿、蓝、透明度各占像素的哪几位（没有就是 0），以及调色板从哪里开始。
fn read_masks(dib: &[u8]) -> Option<([u32; 4], u32)> {
    const BI_RGB: u32 = 0;
    const BI_BITFIELDS: u32 = 3;
    let header_len = u32_at(dib, 0).filter(|len| matches!(len, 40 | 108 | 124))?;
    match u32_at(dib, 16)? {
        BI_RGB => Some(([0xff_0000, 0xff00, 0xff, 0xff00_0000], header_len)),
        // 掩码都从第 40 字节开始：长的头把它包括在内，40 字节的头则另外跟在后面。
        BI_BITFIELDS => {
            let [red, green, blue] = [u32_at(dib, 40)?, u32_at(dib, 44)?, u32_at(dib, 48)?];
            Some(match header_len {
                40 => ([red, green, blue, !(red | green | blue)], 52),
                _ => ([red, green, blue, u32_at(dib, 52)?], header_len),
            })
        }
        _ => None,
    }
}

fn pixels_to_rgba<'a>(pixels: impl Iterator<Item = &'a [u8]>, masks: [u32; 4]) -> Vec<u8> {
    let mut rgba = Vec::new();
    for pixel in pixels {
        let pixel = match *pixel {
            [b0, b1, b2] => u32::from_le_bytes([b0, b1, b2, 0]),
            [b0, b1, b2, b3] => u32::from_le_bytes([b0, b1, b2, b3]),
            _ => 0,
        };
        rgba.extend(masks.map(|mask| channel(pixel, mask)));
    }
    // 很多程序不管第四个字节，全填 0；那不是全透明。24 位的图没有这个字节，也是全 0。
    if rgba.iter().skip(3).step_by(4).all(|alpha| *alpha == 0) {
        let alphas = rgba.iter_mut().skip(3).step_by(4);
        alphas.for_each(|alpha| *alpha = 255);
    }
    rgba
}

fn u32_at(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*data.get(offset..)?.first_chunk()?))
}

fn to_usize(number: u32) -> Option<usize> {
    number.try_into().ok()
}

/// 取出掩码盖住的几位，放大到 0–255。
fn channel(pixel: u32, mask: u32) -> u8 {
    let shift = mask.trailing_zeros();
    let Some(max) = mask.checked_shr(shift) else {
        return 0;
    };
    let value = (pixel & mask) >> shift;
    // 几乎都是整字节；整屏截图有上千万次，能省一次除法就省。
    let scaled = if max == 0xff {
        value.into()
    } else {
        u64::from(value) * 255 / u64::from(max)
    };
    u8::try_from(scaled).unwrap_or(u8::MAX)
}

/// 把 PNG 转成 `CF_DIB` 的数据：最老的软件也认的 40 字节头、32 位、从下往上。
pub fn png_to_dib(png: &[u8]) -> Result<Vec<u8>, ImageError> {
    let mut decoder = png::Decoder::new(png);
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let (width, height) = reader.info().size();
    if u64::from(width) * u64::from(height) > MAX_IMAGE_BYTES / 4 {
        return Err(ImageError::TooLarge);
    }
    let mut pixels = vec![0; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut pixels)?;
    pixels.truncate(frame.buffer_size());

    // 依次是：头长、宽、高、1 个平面和 32 位、不压缩、像素的字节数，后面四项用不着。
    let (width, height) = (frame.width, frame.height);
    let len = width * height * 4;
    let mut dib = u32_bytes([40, width, height, 1 | 32 << 16, 0, len, 0, 0, 0, 0]);
    dib.reserve_exact(pixels.len() / frame.color_type.samples() * 4);
    for row in pixels.chunks_exact(frame.line_size).rev() {
        for pixel in row.chunks_exact(frame.color_type.samples()) {
            dib.extend(match *pixel {
                [gray] => [gray, gray, gray, 255],
                [gray, alpha] => [gray, gray, gray, alpha],
                [red, green, blue] => [blue, green, red, 255],
                [red, green, blue, alpha] => [blue, green, red, alpha],
                _ => [0; 4],
            });
        }
    }
    Ok(dib)
}

fn u32_bytes<const N: usize>(fields: [u32; N]) -> Vec<u8> {
    fields.into_iter().flat_map(u32::to_le_bytes).collect()
}

fn utf16_bytes(units: impl Iterator<Item = u16>) -> Vec<u8> {
    units.flat_map(u16::to_le_bytes).collect()
}

#[cfg(test)]
mod tests {
    use png::{BitDepth, ColorType};

    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn raw_utf16(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn text_round_trips_as_utf16() {
        assert_eq!(text_to_utf16("中a"), [0x2d, 0x4e, 0x61, 0, 0, 0]);
        for text in ["", "一\r\n二\n三", "表情😀"] {
            assert_eq!(text_from_utf16(&text_to_utf16(text)), text);
        }
    }

    #[test]
    fn text_stops_at_first_nul_and_tolerates_damage() {
        assert_eq!(text_from_utf16(&raw_utf16("前\0后\0")), "前");
        assert_eq!(text_from_utf16(&raw_utf16("没有收尾")), "没有收尾");
        assert_eq!(text_from_utf16(&[0x61, 0, 0x62]), "a");
        assert_eq!(text_from_utf16(&[0x61, 0, 0x00, 0xd8]), "a\u{fffd}");
    }

    #[test]
    fn dropfiles_is_a_header_and_double_nul_list() {
        let long = format!(r"C:\{}\图 片#.png", "长".repeat(400));
        let data = dropfiles([long.encode_utf16(), r"D:\b.txt".encode_utf16()]);
        let expected_header = [20_u32, 0, 0, 0, 1].map(u32::to_le_bytes).concat();
        let (header, list) = data.split_at(20);
        assert_eq!(header, expected_header);
        assert_eq!(list, raw_utf16(&format!("{long}\0D:\\b.txt\0\0")));
    }

    #[test]
    fn content_is_written_in_every_useful_format() -> TestResult {
        let text = encode(&ClipboardContent::Text("一\r\n二".into()));
        assert_eq!(text, [(Format::Text, text_to_utf16("一\r\n二"))]);

        let html = "<p>中</p><p>文</p>";
        assert_eq!(
            encode(&ClipboardContent::Html(html.into())),
            [
                (Format::Html, html_to_cf(html)),
                (Format::Text, text_to_utf16("中\n文")),
            ]
        );

        let png = dib_to_png(&dib(40, (1, 1), 32, RGB, &[], &[1, 2, 3, 4]))?;
        assert_eq!(
            encode(&ClipboardContent::Png(png.clone())),
            [(Format::Png, png.clone()), (Format::Dib, png_to_dib(&png)?)]
        );
        let broken = b"\x89PNG".to_vec();
        assert_eq!(
            encode(&ClipboardContent::Png(broken.clone())),
            [(Format::Png, broken)]
        );
        Ok(())
    }

    #[test]
    fn unusable_formats_fall_through_to_the_next() -> TestResult {
        let image = dib(40, (1, 1), 32, RGB, &[], &[1, 2, 3, 4]);
        let html = html_to_cf("<b>x</b>");
        let text = text_to_utf16("x");
        let read = |dib: &[u8], html: &[u8], text: &[u8]| {
            decode_without_png(Some(dib.into()), Some(html.into()), Some(text.into()))
        };
        assert_eq!(
            read(&image, &html, &text),
            Some(ClipboardContent::Png(dib_to_png(&image)?))
        );
        let from_html = Some(ClipboardContent::Html("<b>x</b>".into()));
        assert_eq!(read(b"broken", &html, &text), from_html);
        let from_text = Some(ClipboardContent::Text("x".into()));
        for bad_html in [&b"broken"[..], &html_to_cf("")] {
            assert_eq!(read(b"broken", bad_html, &text), from_text);
        }
        assert_eq!(read(b"broken", b"broken", &text_to_utf16("")), None);
        assert_eq!(decode_without_png(None, None, Some(text)), from_text);
        assert_eq!(decode_without_png(None, None, None), None);
        Ok(())
    }

    fn number_after(text: &str, name: &str) -> Option<usize> {
        let digits = text.split_once(name)?.1.get(..10)?;
        digits.parse().ok()
    }

    #[test]
    fn cf_html_positions_are_byte_offsets() {
        let fragment = "<b>中文</b> & StartFragment:0000000001";
        let data = html_to_cf(fragment);
        let text = String::from_utf8_lossy(&data);
        let part = |start: &str, end: &str| {
            data.get(number_after(&text, start)?..number_after(&text, end)?)
        };
        let page =
            format!("<html><body><!--StartFragment-->{fragment}<!--EndFragment--></body></html>");
        assert_eq!(part("StartHTML:", "EndHTML:"), Some(page.as_bytes()));
        assert_eq!(
            part("StartFragment:", "EndFragment:"),
            Some(fragment.as_bytes())
        );
        assert!(text.starts_with("Version:0.9\r\n"));
        assert_eq!(html_from_cf(&data).as_deref(), Some(fragment));
    }

    #[test]
    fn cf_html_ignores_bytes_after_the_page() {
        let mut data = html_to_cf("中文");
        data.extend([0, 0, 0xff, 0xfe, 0x80]);
        assert_eq!(html_from_cf(&data).as_deref(), Some("中文"));
    }

    #[test]
    fn cf_html_accepts_other_line_ends_and_header_lines() {
        for line_end in ["\n", "\r", "\r\n"] {
            let header = |start: usize| {
                [
                    "Version:1.0",
                    "StartHTML:-1",
                    "EndHTML:-1",
                    &format!("StartFragment:{start:04}"),
                    &format!("EndFragment:{:04}", start + 3),
                    "SourceURL:https://例子.中国/",
                    "",
                ]
                .join(line_end)
            };
            let start = header(0).len() + "<i>".len();
            let data = header(start) + "<i>abc</i>";
            assert_eq!(
                html_from_cf(data.as_bytes()).as_deref(),
                Some("abc"),
                "{line_end:?}"
            );
        }
    }

    #[test]
    fn cf_html_with_unreasonable_positions_is_no_html() {
        let page = |start: &str, end: &str| {
            format!("Version:0.9\r\nStartFragment:{start}\r\nEndFragment:{end}\r\n<b>中</b>")
        };
        let at = page("00", "00").len() - "中</b>".len();
        let good = page(&format!("{at}"), &format!("{}", at + 3));
        assert_eq!(html_from_cf(good.as_bytes()).as_deref(), Some("中"));

        for (start, end) in [
            ("99", "98"),
            ("10", "9999"),
            ("99999999999999999999999", "99999999999999999999999"),
            ("-1", "-1"),
            ("", ""),
            // 指到了头里面。
            ("00", "10"),
            // 切在一个汉字中间。
            (&format!("{at}"), &format!("{}", at + 2)),
        ] {
            assert_eq!(
                html_from_cf(page(start, end).as_bytes()),
                None,
                "{start}–{end}"
            );
        }
        for data in [
            &b""[..],
            b"\0\0\0",
            b"Version:0.9",
            b"<b>StartFragment:1\r\nEndFragment:5\r\n</b>",
            b"Version:0.9\r\nStartFragment:5\r\n<b>x</b>",
        ] {
            assert_eq!(html_from_cf(data), None);
        }
    }

    const RGB: u32 = 0;
    const BITFIELDS: u32 = 3;

    /// 拼一个位图：头不够长的部分补零，`masks` 从第 40 字节写起。
    fn dib(
        header: u32,
        size: (i32, i32),
        bits: u32,
        kind: u32,
        masks: &[u32],
        pixels: &[u8],
    ) -> Vec<u8> {
        let (width, height) = size;
        let fields = [
            header,
            width.cast_unsigned(),
            height.cast_unsigned(),
            1 | bits << 16,
            kind,
            0,
            0,
            0,
            0,
            0,
        ];
        let mut dib: Vec<u8> = fields
            .iter()
            .chain(masks)
            .flat_map(|field| field.to_le_bytes())
            .collect();
        let header_len = usize::try_from(header).unwrap_or_default();
        dib.resize(dib.len().max(header_len), 0);
        dib.extend(pixels);
        dib
    }

    /// 解成（宽、高、每像素 RGBA）。
    fn decode(png: &[u8]) -> Result<(u32, u32, Vec<u8>), png::DecodingError> {
        let mut reader = png::Decoder::new(png).read_info()?;
        assert_eq!(
            reader.output_color_type(),
            (ColorType::Rgba, BitDepth::Eight)
        );
        let mut pixels = vec![0; reader.output_buffer_size()];
        let frame = reader.next_frame(&mut pixels)?;
        Ok((frame.width, frame.height, pixels))
    }

    #[test]
    fn dib_32_bit_rows_go_both_ways() -> TestResult {
        // 每行一个像素，蓝绿红透明。
        let pixels = [1, 2, 3, 4, 5, 6, 7, 8];
        for header in [40, 108, 124] {
            let bottom_up = dib_to_png(&dib(header, (1, 2), 32, RGB, &[], &pixels))?;
            assert_eq!(decode(&bottom_up)?, (1, 2, vec![7, 6, 5, 8, 3, 2, 1, 4]));
            let top_down = dib_to_png(&dib(header, (1, -2), 32, RGB, &[], &pixels))?;
            assert_eq!(decode(&top_down)?, (1, 2, vec![3, 2, 1, 4, 7, 6, 5, 8]));
        }
        Ok(())
    }

    #[test]
    fn dib_24_bit_rows_are_padded_and_opaque() -> TestResult {
        for (width, padding) in [(1_u8, 1), (2, 2), (3, 3), (4, 0)] {
            let row = |first: u8| (first..).take(usize::from(width) * 3).collect::<Vec<u8>>();
            let filler = vec![0xEE; padding];
            let pixels = [row(1), filler.clone(), row(101), filler].concat();
            let png = dib_to_png(&dib(40, (i32::from(width), 2), 24, RGB, &[], &pixels))?;
            let expected: Vec<u8> = [row(101), row(1)]
                .concat()
                .chunks(3)
                .flat_map(|bgr| bgr.iter().rev().copied().chain([255]).collect::<Vec<u8>>())
                .collect();
            assert_eq!(decode(&png)?, (u32::from(width), 2, expected));
        }
        Ok(())
    }

    #[test]
    fn dib_with_all_zero_fourth_byte_is_opaque() -> TestResult {
        let opaque = dib_to_png(&dib(40, (2, 1), 32, RGB, &[], &[1, 2, 3, 0, 4, 5, 6, 0]))?;
        assert_eq!(decode(&opaque)?.2, [3, 2, 1, 255, 6, 5, 4, 255]);
        let mixed = dib_to_png(&dib(40, (2, 1), 32, RGB, &[], &[1, 2, 3, 0, 4, 5, 6, 9]))?;
        assert_eq!(decode(&mixed)?.2, [3, 2, 1, 0, 6, 5, 4, 9]);
        Ok(())
    }

    #[test]
    fn dib_masks_choose_the_channels() -> TestResult {
        let swapped = [0xff, 0xff00, 0xff_0000];
        // 40 字节头：掩码跟在头后面，剩下的字节是透明度。
        let short = dib_to_png(&dib(40, (1, 1), 32, BITFIELDS, &swapped, &[1, 2, 3, 4]))?;
        assert_eq!(decode(&short)?.2, [1, 2, 3, 4]);
        for header in [108, 124] {
            let with_alpha = [&swapped[..], &[0xff00_0000]].concat();
            let png = dib_to_png(&dib(
                header,
                (1, 1),
                32,
                BITFIELDS,
                &with_alpha,
                &[1, 2, 3, 4],
            ))?;
            assert_eq!(decode(&png)?.2, [1, 2, 3, 4]);
            // 透明度的掩码为 0：第四个字节没有意义。
            let png = dib_to_png(&dib(header, (1, 1), 32, BITFIELDS, &swapped, &[1, 2, 3, 4]))?;
            assert_eq!(decode(&png)?.2, [1, 2, 3, 255]);
        }
        // 每色 10 位。
        let deep = [0x3ff0_0000, 0xf_fc00, 0x3ff];
        let pixel = (0x3ff_u32 << 20 | 0x200).to_le_bytes();
        let png = dib_to_png(&dib(40, (1, 1), 32, BITFIELDS, &deep, &pixel))?;
        assert_eq!(decode(&png)?.2, [255, 0, 127, 255]);
        Ok(())
    }

    #[test]
    fn dib_skips_the_optional_palette() -> TestResult {
        let mut data = dib(
            40,
            (1, 1),
            24,
            RGB,
            &[],
            &[9, 9, 9, 9, 9, 9, 9, 9, 1, 2, 3, 0],
        );
        data.splice(32..36, 2_u32.to_le_bytes());
        assert_eq!(decode(&dib_to_png(&data)?)?.2, [3, 2, 1, 255]);
        Ok(())
    }

    #[test]
    fn dib_that_does_not_add_up_is_an_error() {
        let bad = |data: &[u8]| matches!(dib_to_png(data), Err(ImageError::BadDib));

        for (header, bits, kind) in [
            (40, 32, RGB),
            (40, 24, RGB),
            (40, 32, BITFIELDS),
            (124, 32, RGB),
        ] {
            let masks: &[u32] = if kind == BITFIELDS {
                &[0xff_0000, 0xff00, 0xff]
            } else {
                &[]
            };
            let whole = dib(header, (1, 2), bits, kind, masks, &[7; 8]);
            assert!(!bad(&whole));
            for len in 0..whole.len() {
                assert!(bad(whole.get(..len).unwrap_or_default()), "只剩 {len} 字节");
            }
        }
        for size in [
            (0, 1),
            (1, 0),
            (-1, 1),
            (3, 1),
            (1, 3),
            (1, -3),
            (1, i32::MIN),
            (i32::MAX, i32::MAX),
            (i32::MAX, i32::MIN),
            (30_000, 30_000),
            (i32::MIN, 1),
        ] {
            assert!(bad(&dib(40, size, 32, RGB, &[], &[7; 8])), "{size:?}");
        }
        for (header, bits, kind) in [
            (12, 32, RGB),
            (52, 32, RGB),
            (u32::MAX, 32, RGB),
            (40, 16, RGB),
            (40, 8, RGB),
            (40, 0, RGB),
            (40, 32, 1),
            (40, 32, 5),
        ] {
            assert!(bad(&dib(
                header.min(4096),
                (1, 1),
                bits,
                kind,
                &[],
                &[7; 64]
            )));
        }
        let mut huge_palette = dib(40, (1, 1), 32, RGB, &[], &[7; 64]);
        huge_palette.splice(32..36, u32::MAX.to_le_bytes());
        assert!(bad(&huge_palette));
    }

    struct Sample {
        color: ColorType,
        depth: BitDepth,
        palette: &'static [u8],
        transparent: &'static [u8],
        data: &'static [u8],
        /// 两个像素一行、共两行的 RGBA。
        rgba: [u8; 16],
    }

    fn sample_png(sample: &Sample) -> Result<Vec<u8>, png::EncodingError> {
        let mut png = Vec::new();
        let mut encoder = png::Encoder::new(&mut png, 2, 2);
        encoder.set_color(sample.color);
        encoder.set_depth(sample.depth);
        if !sample.palette.is_empty() {
            encoder.set_palette(sample.palette);
        }
        if !sample.transparent.is_empty() {
            encoder.set_trns(sample.transparent);
        }
        let mut writer = encoder.write_header()?;
        writer.write_image_data(sample.data)?;
        writer.finish()?;
        Ok(png)
    }

    /// 四个灰度像素。
    const fn grays(a: u8, b: u8, c: u8, d: u8) -> [u8; 16] {
        [a, a, a, 255, b, b, b, 255, c, c, c, 255, d, d, d, 255]
    }

    #[test]
    fn png_of_every_color_type_survives_the_dib() -> TestResult {
        const COLORS: [u8; 16] = [1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255];
        const FADED: [u8; 16] = [1, 2, 3, 40, 4, 5, 6, 50, 7, 8, 9, 0, 10, 11, 12, 255];
        const PALETTE: &[u8] = &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        const FADES: &[u8] = &[40, 50, 0];
        const PLAIN: &[u8] = &[];
        use BitDepth::{Eight, Four, One, Sixteen, Two};
        use ColorType::{Grayscale, GrayscaleAlpha, Indexed, Rgb, Rgba};

        let sample = |color, depth, palette, transparent, data, rgba| Sample {
            color,
            depth,
            palette,
            transparent,
            data,
            rgba,
        };
        let samples = [
            sample(
                Grayscale,
                One,
                PLAIN,
                PLAIN,
                &[0b0100_0000, 0b1000_0000],
                grays(0, 255, 255, 0),
            ),
            sample(
                Grayscale,
                Two,
                PLAIN,
                PLAIN,
                &[0b0001_0000, 0b1011_0000],
                grays(0, 85, 170, 255),
            ),
            sample(
                Grayscale,
                Four,
                PLAIN,
                PLAIN,
                &[0x01, 0x2f],
                grays(0, 17, 34, 255),
            ),
            sample(
                Grayscale,
                Eight,
                PLAIN,
                PLAIN,
                &[0, 9, 80, 255],
                grays(0, 9, 80, 255),
            ),
            sample(Grayscale, Eight, PLAIN, &[0, 9], &[8, 9, 80, 255], {
                let mut rgba = grays(8, 9, 80, 255);
                rgba[7] = 0;
                rgba
            }),
            sample(
                Grayscale,
                Sixteen,
                PLAIN,
                PLAIN,
                &[0, 1, 9, 1, 80, 1, 255, 1],
                grays(0, 9, 80, 255),
            ),
            sample(
                GrayscaleAlpha,
                Eight,
                PLAIN,
                PLAIN,
                &[1, 40, 2, 50, 3, 0, 4, 255],
                [1, 1, 1, 40, 2, 2, 2, 50, 3, 3, 3, 0, 4, 4, 4, 255],
            ),
            sample(
                GrayscaleAlpha,
                Sixteen,
                PLAIN,
                PLAIN,
                &[1, 9, 40, 9, 2, 9, 50, 9, 3, 9, 0, 9, 4, 9, 255, 9],
                [1, 1, 1, 40, 2, 2, 2, 50, 3, 3, 3, 0, 4, 4, 4, 255],
            ),
            sample(Rgb, Eight, PLAIN, PLAIN, PALETTE, COLORS),
            sample(
                Rgb,
                Sixteen,
                PLAIN,
                PLAIN,
                &[
                    1, 0, 2, 0, 3, 0, 4, 0, 5, 0, 6, 0, 7, 0, 8, 0, 9, 0, 10, 0, 11, 0, 12, 0,
                ],
                COLORS,
            ),
            sample(Rgba, Eight, PLAIN, PLAIN, &FADED, FADED),
            sample(
                Rgba,
                Sixteen,
                PLAIN,
                PLAIN,
                &[
                    1, 0, 2, 0, 3, 0, 40, 0, 4, 0, 5, 0, 6, 0, 50, 0, 7, 0, 8, 0, 9, 0, 0, 0, 10,
                    0, 11, 0, 12, 0, 255, 0,
                ],
                FADED,
            ),
            sample(
                Indexed,
                Two,
                PALETTE,
                PLAIN,
                &[0b0001_0000, 0b1011_0000],
                COLORS,
            ),
            sample(Indexed, Four, PALETTE, FADES, &[0x01, 0x23], FADED),
            sample(Indexed, Eight, PALETTE, FADES, &[0, 1, 2, 3], FADED),
        ];
        for sample in &samples {
            let dib = png_to_dib(&sample_png(sample)?)?;
            let (width, height, rgba) = decode(&dib_to_png(&dib)?)?;
            let name = (sample.color, sample.depth);
            assert_eq!((width, height), (2, 2), "{name:?}");
            assert_eq!(rgba, sample.rgba, "{name:?}");
        }
        Ok(())
    }

    #[test]
    fn dib_from_png_has_the_plainest_layout() -> TestResult {
        let png = sample_png(&Sample {
            color: ColorType::Rgba,
            depth: BitDepth::Eight,
            palette: &[],
            transparent: &[],
            data: &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
            rgba: [0; 16],
        })?;
        let bottom_up = [11, 10, 9, 12, 15, 14, 13, 16, 3, 2, 1, 4, 7, 6, 5, 8];
        let mut expected = dib(40, (2, 2), 32, RGB, &[], &bottom_up);
        expected.splice(20..24, 16_u32.to_le_bytes());
        assert_eq!(png_to_dib(&png)?, expected);
        Ok(())
    }

    /// 只有头是真的，像素一个也没有。
    fn hollow_png(width: u32, height: u32) -> Result<Vec<u8>, png::EncodingError> {
        let mut png = Vec::new();
        let encoder = png::Encoder::new(&mut png, width, height);
        encoder.write_header()?.write_chunk(png::chunk::IDAT, &[])?;
        Ok(png)
    }

    #[test]
    fn png_over_256_mebibytes_is_refused() -> TestResult {
        let result = |width, height| hollow_png(width, height).map(|png| png_to_dib(&png));
        for (width, height) in [(8193, 8192), (8192, 8193), (1, 0x7fff_ffff)] {
            assert!(matches!(result(width, height)?, Err(ImageError::TooLarge)));
        }
        assert!(result(0x7fff_ffff, 0x7fff_ffff)?.is_err());
        // 刚好 256 MiB 的不拦，这里只是没有像素可解。
        assert!(matches!(result(8192, 8192)?, Err(ImageError::Decode(_))));
        Ok(())
    }

    #[test]
    fn damaged_data_does_not_panic() -> TestResult {
        let png = dib_to_png(&dib(40, (3, 2), 24, RGB, &[], &[7; 24]))?;
        let dib = png_to_dib(&png)?;
        let html = html_to_cf("<b>中文</b>");
        // 用固定的种子，失败了能重现。
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        for _ in 0..20_000 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let [low, high, value, len, ..] = state.to_le_bytes();
            let damage = |good: &[u8]| {
                let mut bad = good.to_vec();
                let at = usize::from(u16::from_le_bytes([low, high])) % bad.len();
                bad.splice(at..=at, [value]);
                bad.truncate(bad.len() - usize::from(len % 4));
                bad
            };
            let _ = png_to_dib(&damage(&png));
            let _ = dib_to_png(&damage(&dib));
            let _ = html_from_cf(&damage(&html));
            let noise = state.to_le_bytes();
            let _ = (
                png_to_dib(&noise),
                dib_to_png(&noise),
                html_from_cf(&noise),
                text_from_utf16(&noise),
            );
        }
        Ok(())
    }
}
