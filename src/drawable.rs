//! Translate the literal, filled-path subset of Android VectorDrawable to SVG.
use anyhow::{Context, Result, ensure};
use roxmltree::Node;
use std::fmt::Write;

const ANDROID: &str = "http://schemas.android.com/apk/res/android";

fn check(node: Node<'_, '_>, allowed: &[&str]) -> Result<()> {
    for attr in node.attributes() {
        ensure!(
            attr.namespace() == Some(ANDROID) && allowed.contains(&attr.name()),
            "unsupported vector attribute {}",
            attr.name()
        );
    }
    Ok(())
}

fn color(hex: &str) -> Result<(u32, f32)> {
    let hex = hex
        .strip_prefix('#')
        .context("vector requires literal fillColor")?;
    let value = u32::from_str_radix(hex, 16)?;
    let argb = match hex.len() {
        3 | 4 => {
            let mut expanded = 0;
            for shift in [12, 8, 4, 0] {
                expanded = (expanded << 8) | (((value >> shift) & 15) * 17);
            }
            expanded
        }
        6 | 8 => value,
        _ => anyhow::bail!("unsupported fillColor"),
    };
    let alpha = if matches!(hex.len(), 4 | 8) {
        (argb >> 24) as f32 / 255.0
    } else {
        1.0
    };
    Ok((argb & 0xffffff, alpha))
}

pub(crate) fn svg(data: &[u8]) -> Result<Option<String>> {
    if !data.windows(7).any(|w| w == b"<vector") {
        return Ok(None);
    }
    let doc = roxmltree::Document::parse(std::str::from_utf8(data)?)?;
    let root = doc.root_element();
    if !root.has_tag_name("vector") {
        return Ok(None);
    }
    check(
        root,
        &[
            "name",
            "width",
            "height",
            "viewportWidth",
            "viewportHeight",
            "alpha",
        ],
    )?;
    let size = |name: &str| -> Result<f32> {
        let raw = root
            .attribute((ANDROID, name))
            .with_context(|| format!("missing {name}"))?;
        let n = raw.strip_suffix("dp").unwrap_or(raw).parse::<f32>()?;
        ensure!(n > 0.0, "invalid {name}");
        Ok(n)
    };
    let (w, h) = (size("width")?, size("height")?);
    let (vw, vh) = (size("viewportWidth")?, size("viewportHeight")?);
    let alpha = root
        .attribute((ANDROID, "alpha"))
        .unwrap_or("1")
        .parse::<f32>()?;
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {vw} {vh}" preserveAspectRatio="none"><g opacity="{alpha}">"#
    );
    for path in root.children().filter(Node::is_element) {
        ensure!(
            path.has_tag_name("path") && !path.children().any(|n| n.is_element()),
            "only flat vector paths are supported"
        );
        check(
            path,
            &["name", "pathData", "fillColor", "fillAlpha", "fillType"],
        )?;
        let attr = |name: &str| path.attribute((ANDROID, name));
        let d = attr("pathData").context("missing pathData")?;
        let (rgb, a) = color(attr("fillColor").context("missing fillColor")?)?;
        let opacity = a * attr("fillAlpha").unwrap_or("1").parse::<f32>()?;
        let rule = match attr("fillType").unwrap_or("nonZero") {
            "evenOdd" => "evenodd",
            "nonZero" => "nonzero",
            _ => anyhow::bail!("unsupported fillType"),
        };
        let d = d.replace('&', "&amp;").replace('"', "&quot;");
        write!(
            svg,
            r##"<path d="{d}" fill="#{rgb:06x}" fill-opacity="{opacity}" fill-rule="{rule}"/>"##
        )?;
    }
    svg.push_str("</g></svg>");
    Ok(Some(svg))
}
