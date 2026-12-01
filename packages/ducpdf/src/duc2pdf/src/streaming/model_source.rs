use hipdf::fonts::{Font, TextOperations};
use hipdf::lopdf::content::Operation;

const TAB_SIZE: usize = 4;
const LINE_HEIGHT: f32 = 1.4;

pub(super) fn stream_model_source(
    code: &str,
    width: f32,
    height: f32,
    resource_name: &str,
    font: &Font,
) -> Vec<Operation> {
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return Vec::new();
    }

    let mut ops = vec![
        Operation::new("rg", vec![0.96.into(), 0.96.into(), 0.96.into()]),
        Operation::new(
            "re",
            vec![0.into(), (-height).into(), width.into(), height.into()],
        ),
        Operation::new("f", vec![]),
    ];
    if code.trim().is_empty() {
        return ops;
    }

    let lines: Vec<_> = code.lines().map(expand_tabs).collect();
    let widest = lines
        .iter()
        .map(|line| font.text_width(line, 1.0))
        .fold(1.0, f32::max);
    let padding = width.min(height) * 0.06;
    let font_size = ((width - 2.0 * padding) / widest)
        .min((height - 2.0 * padding) / (lines.len() as f32 * LINE_HEIGHT))
        .min(height / 8.0);

    ops.push(Operation::new(
        "rg",
        vec![0.12.into(), 0.12.into(), 0.12.into()],
    ));
    ops.push(TextOperations::begin_text());
    ops.push(TextOperations::set_font(resource_name, font_size));
    ops.push(TextOperations::position(padding, -padding - font_size));
    for (index, line) in lines.iter().enumerate() {
        if index != 0 {
            ops.push(TextOperations::position(0.0, -font_size * LINE_HEIGHT));
        }
        if font.needs_utf16_encoding() {
            ops.push(TextOperations::show_encoded(font.encode_text(line)));
        } else {
            ops.push(TextOperations::show(line));
        }
    }
    ops.push(TextOperations::end_text());
    ops
}

fn expand_tabs(line: &str) -> String {
    let mut normalized = String::with_capacity(line.len());
    let mut column = 0;
    for character in line.chars() {
        if character == '\t' {
            let spaces = TAB_SIZE - column % TAB_SIZE;
            normalized.extend(std::iter::repeat_n(' ', spaces));
            column += spaces;
        } else {
            normalized.push(character);
            column += 1;
        }
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_preserves_blank_lines_and_editor_tab_stops() {
        let font = Font::from_bytes(
            include_bytes!("../../fonts/RobotoMono-Variable.ttf").to_vec(),
            None,
        )
        .unwrap();
        let operations = stream_model_source(
            "def helper():\r\n\tif ready:\r\n\r\n\t  \treturn True",
            400.0,
            160.0,
            "CodeFont",
            &font,
        );
        let lines: Vec<_> = operations
            .iter()
            .filter(|op| op.operator == "Tj")
            .map(|op| op.operands[0].as_str().unwrap())
            .collect();
        assert_eq!(
            lines,
            ["def helper():", "    if ready:", "", "        return True"]
                .map(|line| font.encode_text(line)),
        );
        let positions: Vec<_> = operations.iter().filter(|op| op.operator == "Td").collect();
        assert_eq!(positions.len(), lines.len());
        assert!(positions[1..]
            .iter()
            .all(|op| op.operands == positions[1].operands));
        assert_eq!(positions[1].operands[0].as_f32().unwrap(), 0.0);
    }
}
