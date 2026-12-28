//! 从 HTML 里取出纯文字。

/// 有些地方只认纯文字（浏览器地址栏、终端），写 HTML 时附带的那一份由它得来。
pub fn html_to_text(html: &str) -> String {
    let mut reader = Reader::default();
    let mut rest = html;
    while let Some((plain, marked)) = split_before_markup(rest) {
        reader.text.push_str(plain);
        let after = reader
            .read_entity(marked)
            .or_else(|| reader.read_markup(marked));
        rest = after.unwrap_or_else(|| {
            let (mark, after) = marked.split_at_checked(1).unwrap_or((marked, ""));
            reader.text.push_str(mark);
            after
        });
    }
    reader.text.push_str(rest);
    reader.text.trim().to_owned()
}

#[derive(Default)]
struct Reader {
    text: String,
    /// 当前单元格、或单元格之间的空隙，从 `text` 的哪里开始。
    part_start: usize,
    row_has_cell: bool,
    /// 已经知道后面再也没有的收尾。不记住的话，一长串没收尾的 `<!--` 会各自找到底，用时变成平方。
    missing: Vec<&'static str>,
}

impl Reader {
    /// 解开开头的实体，返回它后面的内容；不认识就返回 `None`。
    fn read_entity<'a>(&mut self, marked: &'a str) -> Option<&'a str> {
        let entity = marked.strip_prefix('&')?;
        let end = entity.find(|c: char| !c.is_ascii_alphanumeric() && c != '#')?;
        let (name, after) = entity.split_at_checked(end)?;
        let after = after.strip_prefix(';')?;
        self.text.push(match name {
            // 数字的写法是同一个字符。
            "nbsp" | "#160" | "#xa0" | "#xA0" => ' ',
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => decode_number(name.strip_prefix('#')?)?,
        });
        Some(after)
    }

    /// 处理开头的注释或标签，返回它后面的内容；不像标签就返回 `None`。
    fn read_markup<'a>(&mut self, marked: &'a str) -> Option<&'a str> {
        // 从第二个减号之前找起，`<!-->` 也算完整的注释。
        if marked.starts_with("<!--")
            && let Some(end) = self.find_end(marked.get(2..)?, "-->")
        {
            return end.get(3..);
        }
        let (name, after) = split_tag(marked)?;
        match name.to_ascii_lowercase().as_str() {
            "br" | "/br" | "/p" | "/div" | "/li" | "/h1" | "/h2" | "/h3" | "/h4" | "/h5"
            | "/h6" => self.text.push('\n'),
            "table" => self.part_start = self.text.len(),
            "tr" => {
                self.end_table_part("");
                self.row_has_cell = false;
            }
            "td" | "th" => {
                self.end_table_part(if self.row_has_cell { "\t" } else { "" });
                self.row_has_cell = true;
            }
            "/td" | "/th" => self.end_table_part(""),
            "/tr" => self.end_table_part("\n"),
            "style" => return self.find_end(after, "</style").or(Some(after)),
            "script" => return self.find_end(after, "</script").or(Some(after)),
            _ => {}
        }
        Some(after)
    }

    /// 标签之间的换行和缩进只是源码的排版，单元格末尾的换行来自里面的段落，
    /// 留着会把一行表格拆成几行。
    fn end_table_part(&mut self, separator: &str) {
        let part = self.text.get(self.part_start..).unwrap_or_default();
        self.text.truncate(self.part_start + part.trim_end().len());
        self.text.push_str(separator);
        self.part_start = self.text.len();
    }

    /// 从收尾的标记开始的内容，不分大小写。
    fn find_end<'a>(&mut self, text: &'a str, end: &'static str) -> Option<&'a str> {
        if self.missing.contains(&end) {
            return None;
        }
        let mut windows = text.as_bytes().windows(end.len());
        let found = windows.position(|window| window.eq_ignore_ascii_case(end.as_bytes()));
        if found.is_none() {
            self.missing.push(end);
        }
        text.get(found?..)
    }
}

/// 在下一个可能是标签或实体的地方切开。
///
/// 别的 `<`、`&` 都是普通字符，要成片跳过去：输入可能有 10 MiB。
fn split_before_markup(text: &str) -> Option<(&str, &str)> {
    let mut pairs = text.as_bytes().windows(2);
    text.split_at_checked(pairs.position(|pair| {
        matches!(
            pair,
            [b'<', b'/' | b'!' | b'?' | b'a'..=b'z' | b'A'..=b'Z']
                | [b'&', b'#' | b'a'..=b'z' | b'A'..=b'Z']
        )
    })?)
}

/// 拆出标签名（收尾的带着斜杠）和整个标签后面的内容；不像标签就返回 `None`。
fn split_tag(marked: &str) -> Option<(&str, &str)> {
    let tag = marked.strip_prefix('<')?;
    let bare = tag.strip_prefix('/').unwrap_or(tag);
    if !bare.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '!' | '?')) {
        return None;
    }
    // 引号也算名字的结尾，后面数引号时才不会漏掉它。
    let ends_name = |c: char| matches!(c, '<' | '>' | '/' | '"' | '\'') || c.is_ascii_whitespace();
    let name_len = tag.len() - bare.len() + bare.find(ends_name)?;
    let (name, attributes) = tag.split_at_checked(name_len)?;
    Some((name, skip_attributes(attributes)?))
}

/// 标签的 `>` 后面的内容。
///
/// 引号外又遇到 `<`，说明这个标签没有收尾：当成普通文字，才不会吃掉后面的内容，
/// 也保证一长串没收尾的标签不会各自扫到底。
fn skip_attributes(mut rest: &str) -> Option<&str> {
    loop {
        let mut chars = rest.get(rest.find(['>', '<', '"', '\''])?..)?.chars();
        let mark = chars.next()?;
        let after = chars.as_str();
        rest = match mark {
            '>' => return Some(after),
            '<' => return None,
            quote => after
                .split_once(quote)
                .map_or(after, |(_, outside)| outside),
        };
    }
}

fn decode_number(digits: &str) -> Option<char> {
    let code = match digits.strip_prefix(['x', 'X']) {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => digits.parse(),
    };
    // 系统的文字到 NUL 为止，解出来会截断后面的内容。
    char::from_u32(code.ok()?).filter(|decoded| *decoded != '\0')
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::html_to_text;

    #[track_caller]
    fn check(cases: &[(&str, &str)]) {
        for (html, text) in cases {
            assert_eq!(html_to_text(html), *text, "输入：{html}");
        }
    }

    #[test]
    fn drops_tags_and_keeps_text() {
        check(&[
            ("<b>粗</b>和<i class=x>斜</i>", "粗和斜"),
            ("没有标签", "没有标签"),
            ("", ""),
            ("<!DOCTYPE html><html><body>正文</body></html>", "正文"),
            ("<?xml version=\"1.0\"?>正文", "正文"),
        ]);
    }

    #[test]
    fn breaks_lines_where_blocks_end() {
        check(&[
            ("一<br>二<br/>三<BR />四", "一\n二\n三\n四"),
            ("<p>一</p><p>二</p>", "一\n二"),
            ("<div>一</div>二", "一\n二"),
            ("<ul><li>一</li><li>二</li></ul>", "一\n二"),
        ]);
        for level in 1..=6 {
            let html = format!("<h{level}>题</h{level}>文");
            assert_eq!(html_to_text(&html), "题\n文");
        }
    }

    #[test]
    fn separates_cells_with_tabs() {
        check(&[
            (
                "<table><tr><th>甲</th><th>乙</th></tr><tr><td>1</td><td>2</td></tr></table>完",
                "甲\t乙\n1\t2\n完",
            ),
            ("<tr><td>1</td><td></td><td>3</td></tr>", "1\t\t3"),
        ]);
    }

    #[test]
    fn source_layout_does_not_split_a_table_row() {
        check(&[
            (
                "<p>前</p><table>\r\n <tr>\r\n  <td>1</td>\r\n  <td>2</td>\r\n </tr>\r\n <tr>\r\n  <td>3</td>\r\n  <td>4</td>\r\n </tr>\r\n</table>",
                "前\n1\t2\n3\t4",
            ),
            ("<tr><td><p>1</p></td><td><p>2</p></td></tr>", "1\t2"),
            ("<tr><td>7</td><td>    缩进</td></tr>", "7\t    缩进"),
        ]);
    }

    #[test]
    fn matches_whole_tag_names() {
        check(&[
            ("一<param>二</param>三<picture>四</picture>五", "一二三四五"),
            ("一<brx>二<b>三</b><line>四</line>", "一二三四"),
            ("<styled>留着</styled>", "留着"),
            ("<P\nclass=a>一</P\n>二", "一\n二"),
        ]);
    }

    #[test]
    fn drops_comments_styles_and_scripts_with_content() {
        check(&[
            ("一<!-- <b>藏</b> > -->二", "一二"),
            ("一<!---->二<!-->三", "一二三"),
            ("一<style type=\"text/css\">p > a { }</style>二", "一二"),
            ("一<SCRIPT>if (a < b) '</b>'</Script >二", "一二"),
        ]);
    }

    #[test]
    fn quoted_attributes_may_contain_brackets() {
        check(&[
            ("<a title=\"a > b\">一</a>", "一"),
            ("<a title='<b> \" >' href=\"'>\">二</a>", "二"),
        ]);
    }

    #[test]
    fn decodes_entities_once() {
        check(&[
            ("a&nbsp;b", "a b"),
            ("&lt;b&gt; &quot;&apos;&amp;", "<b> \"'&"),
            ("&#20013;&#x6587;&#X4E2D;", "中文中"),
            ("a&#160;b&#xa0;c", "a b c"),
            ("&amp;lt;", "&lt;"),
            ("&amp;#60;", "&#60;"),
        ]);
    }

    #[test]
    fn keeps_unknown_entities() {
        check(&[
            (
                "&copy; &foo; &; &#; &#x; &#xZZ;",
                "&copy; &foo; &; &#; &#x; &#xZZ;",
            ),
            (
                "&#0; &#xD800; &#x110000; &#99999999999;",
                "&#0; &#xD800; &#x110000; &#99999999999;",
            ),
            ("a & b && c &lt", "a & b && c &lt"),
            ("?a=1&lang=2&amp", "?a=1&lang=2&amp"),
        ]);
    }

    #[test]
    fn trims_only_the_ends() {
        check(&[(" \n\t<p> 一  二\n\n三 </p>\n ", "一  二\n\n三")]);
    }

    #[test]
    fn broken_html_keeps_following_text() {
        check(&[
            ("1 < 2 而且 3 > 2", "1 < 2 而且 3 > 2"),
            ("a <3 b</ c", "a <3 b</ c"),
            ("一<b 二<i>三</i>", "一<b 二三"),
            ("一<a href=\"x>二", "一二"),
            ("一<a href=\"x>二<b>三</b>", "一二三"),
            ("一<!-- 二<b>三</b>", "一<!-- 二三"),
            ("一<style>二", "一二"),
            ("一<", "一<"),
            ("一<b", "一<b"),
            ("一&", "一&"),
        ]);
    }

    /// 用固定的种子，失败了能重现。
    fn random_html(seed: u64) -> String {
        const PIECES: [&str; 24] = [
            "<", ">", "&", ";", "\"", "'", "=", "/", "!", "--", "-->", "<!--", "<td>", "</tr>",
            "<table>", "</td>", "<style", "</style>", "&#", "x41", "中", "\0", " ", "\u{a0}",
        ];
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let bytes: Vec<u8> = (0..60)
            .flat_map(|_| {
                let pick = next();
                match PIECES.get(usize::try_from(pick % 32).unwrap_or_default()) {
                    Some(piece) => piece.as_bytes().to_vec(),
                    None => pick.to_le_bytes().to_vec(),
                }
            })
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    #[test]
    fn random_bytes_do_not_panic() {
        for seed in 0..20_000 {
            html_to_text(&random_html(seed));
        }
    }

    #[test]
    fn ten_mebibytes_of_broken_html_take_under_a_second() {
        for unit in ["<", "&"] {
            let html = unit.repeat((10 << 20) / unit.len());
            let started = Instant::now();
            // 不用 `assert_eq!`：失败时会把 10 MiB 全打印出来。
            assert!(html_to_text(&html) == html);
            let took = started.elapsed();
            assert!(took < Duration::from_secs(1), "{unit}：{took:?}");
        }
    }

    /// 64 KiB 按正比只要十几毫秒，按平方要好几秒。
    #[test]
    fn time_grows_linearly_for_unclosed_markup() {
        for unit in [
            "<!--",
            "<style>",
            "<script>",
            "<a ",
            "<a \"",
            "<a '\"",
            "<a=\"' \"",
            "\"<a\" ",
            "<a' '",
            "<aaaa",
            "&amp",
            "&#x",
            "<td>",
            "</tr>",
            "<table>",
        ] {
            for tail in ["", ">", "\">"] {
                let html = unit.repeat((64 << 10) / unit.len()) + tail;
                let started = Instant::now();
                html_to_text(&html);
                let took = started.elapsed();
                assert!(took < Duration::from_secs(1), "{unit}…{tail}：{took:?}");
            }
        }
    }
}
