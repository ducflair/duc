use acadrust::objects::ObjectType;
use dwgpdf::pdf::builder::CadToPdfBuilder;
use hipdf::lopdf::{decode_text_string, text_string, Document};
use std::collections::HashSet;

pub(super) fn convert(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut cad = dwgpdf::cad::load_cad_from_bytes(bytes).map_err(|e| e.to_string())?;
    if matches!(
        dwgpdf::cad::detect_format(bytes),
        dwgpdf::cad::CadFormat::Dxf
    ) {
        super::dxf_viewports::restore(&mut cad, bytes);
    }
    // Keep switchable geometry in the PDF, including initially off CAD layers.
    let mut off = HashSet::new();
    for layer in cad.layers.iter_mut() {
        if !layer.is_visible() {
            off.insert(layer.name.clone());
            layer.thaw();
            layer.turn_on();
        }
    }
    let options = dwgpdf::ConversionOptions::default();
    let margin = options.margin_pt;
    let builder = CadToPdfBuilder::new(&cad, options).map_err(|e| e.to_string())?;
    let bounds = *builder.bbox();
    let bytes = builder.build().map_err(|e| e.to_string())?;
    let mut doc = Document::load_mem(&bytes).map_err(|e| e.to_string())?;
    let mut layouts: Vec<_> = cad
        .objects
        .iter()
        .filter_map(|(_, obj)| match obj {
            ObjectType::Layout(l) if l.tab_order > 0 && !l.name.eq_ignore_ascii_case("model") => {
                Some(l)
            }
            _ => None,
        })
        .collect();
    layouts.sort_by_key(|l| (l.tab_order, &l.name));
    let mut pages: Vec<_> = doc.get_pages().into_values().collect();
    let model = pages.pop().ok_or("CAD conversion produced no model page")?;
    // Older dwgpdf releases emit the pages in tab order without their names.
    let legacy_layouts = if doc
        .get_dictionary(model)
        .is_ok_and(|page| page.has(b"DwgPdfLayout"))
    {
        Vec::new()
    } else {
        super::layout_names::legacy_emitted_layouts(&cad, &layouts, pages.len())
    };
    let mm = super::cad_measure::millimetres(cad.header.insertion_units);
    for (index, id) in pages.into_iter().enumerate() {
        let page = doc.get_dictionary_mut(id).map_err(|e| e.to_string())?;
        let name = page.get(b"DwgPdfLayout").and_then(decode_text_string).ok();
        let layout = match &name {
            Some(name) => layouts.iter().copied().find(|layout| &layout.name == name),
            None => legacy_layouts.get(index).copied(),
        };
        if let Some(name) = name.as_deref().or_else(|| layout.map(|l| l.name.as_str())) {
            page.set("DucSpace", text_string(name));
        }
        if let Some(layout) = layout {
            if let Some(mm) = mm {
                super::cad_measure::paper(page, mm, &cad, layout);
            }
        }
    }
    let model = doc.get_dictionary_mut(model).map_err(|e| e.to_string())?;
    model.set("DucSpace", text_string("Model"));
    if let Some(mm) = mm {
        super::cad_measure::model(model, mm, bounds, margin);
    }
    // CAD parsing may assign different PDF object numbers on a subsequent conversion.
    for group in super::pdf::groups(&doc) {
        doc.get_dictionary_mut(group.id)
            .map_err(|e| e.to_string())?
            .set("DucLayerId", text_string(&format!("cad:{}", group.name)));
    }
    let layers = super::pdf::groups(&doc);
    let visibility = layers
        .iter()
        .filter(|g| off.contains(&g.name))
        .map(|g| (g.key(), false))
        .collect();
    super::pdf::set_layers(&mut doc, &layers, &visibility, false)?;
    super::pdf::save(&mut doc)
}
