//! 预览目录：从 Markdown 源码中提取标题，供侧边目录面板导航使用
//!
//! 只识别 ATX 标题（`#` ~ `######`），并跳过代码围栏内的内容，
//! 避免把代码块里以 `#` 开头的注释当成标题。

/// 一个标题
pub struct Heading {
    /// 层级 1..=6
    pub level: usize,
    /// 去掉标记后的纯文本标题
    pub title: String,
    /// 标题行在源码中的字节偏移（用于把文档切段渲染并测量位置）
    pub start: usize,
}

/// 提取全部标题（按出现顺序）
pub fn headings(md: &str) -> Vec<Heading> {
    let mut out = Vec::new();
    // 当前代码围栏的标记（``` 或 ~~~），None 表示不在围栏内
    let mut fence: Option<String> = None;
    let mut offset = 0usize;

    for line in md.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let text = line.trim_end_matches(['\r', '\n']);

        let trimmed = text.trim_start_matches(' ');
        let indent = text.len() - trimmed.len();
        if indent <= 3 {
            let marker = if trimmed.starts_with("```") {
                Some("```")
            } else if trimmed.starts_with("~~~") {
                Some("~~~")
            } else {
                None
            };
            if let Some(m) = marker {
                match &fence {
                    // 遇到同类围栏则关闭
                    Some(open) if open == m => fence = None,
                    // 普通代码块内容里的其他围栏标记不处理
                    Some(_) => {}
                    None => fence = Some(m.to_string()),
                }
                continue;
            }
        }
        if fence.is_some() {
            continue;
        }

        if let Some((level, title)) = parse_atx(trimmed) {
            out.push(Heading { level, title, start });
        }
    }
    out
}

/// 解析一行 ATX 标题，返回 (层级, 纯文本标题)
fn parse_atx(line: &str) -> Option<(usize, String)> {
    let hashes = line.chars().take_while(|c| *c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &line[hashes..];
    // 标题标记后必须是空格或行尾，否则是 `#tag` 这类普通文本
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let mut title = rest.trim();
    // 去掉可选的收尾 #（如 `## 标题 ##`）
    title = title.trim_end_matches('#').trim_end();
    Some((hashes, clean_inline(title)))
}

/// 去掉标题里的行内标记，得到适合放进目录的纯文本
fn clean_inline(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            // 行内代码：直接去掉反引号
            '`' => {}
            // 加粗 / 斜体 / 删除线标记
            '*' | '~' => {}
            '[' => {
                // 链接 / 图片：[文字](地址) → 文字
                let mut text = String::new();
                let mut depth = 1;
                for c in chars.by_ref() {
                    match c {
                        '[' => {
                            depth += 1;
                            text.push(c);
                        }
                        ']' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                            text.push(c);
                        }
                        _ => text.push(c),
                    }
                }
                // 跳过后面的 (地址)
                if chars.peek() == Some(&'(') {
                    let mut depth = 0;
                    for c in chars.by_ref() {
                        match c {
                            '(' => depth += 1,
                            ')' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                out.push_str(&text);
            }
            '!' if chars.peek() == Some(&'[') => {
                // 图片标记：感叹号丢弃，后续由 '[' 分支处理
            }
            _ => out.push(ch),
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_levels_and_offsets() {
        let md = "# 一级\n\n正文\n\n## 二级\n### 三级\n";
        let hs = headings(md);
        assert_eq!(hs.len(), 3);
        assert_eq!((hs[0].level, hs[0].title.as_str()), (1, "一级"));
        assert_eq!((hs[1].level, hs[1].title.as_str()), (2, "二级"));
        assert_eq!((hs[2].level, hs[2].title.as_str()), (3, "三级"));
        // 偏移量必须能切到正确的标题行
        assert!(md[hs[1].start..].starts_with("## 二级"));
        assert!(md[hs[2].start..].starts_with("### 三级"));
    }

    #[test]
    fn ignores_fenced_code() {
        let md = "# 真标题\n\n```sh\n# 这是注释\n```\n\n## 另一个\n";
        let hs = headings(md);
        assert_eq!(hs.len(), 2);
        assert_eq!(hs[0].title, "真标题");
        assert_eq!(hs[1].title, "另一个");
    }

    #[test]
    fn strips_inline_markup() {
        let hs = headings("## **加粗** 与 `代码` 与 [链接](https://a.b) 与 ![图](x.png)\n");
        assert_eq!(hs.len(), 1);
        assert_eq!(hs[0].title, "加粗 与 代码 与 链接 与 图");
    }

    #[test]
    fn ignores_non_headings() {
        let hs = headings("#标签 不是标题\n####### 也不是\n");
        assert!(hs.is_empty());
    }
}
