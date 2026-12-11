import { convertDucToPdf, type ConversionOptions, type DucPdfConverter } from "ducpdf";
import type { ExportedDataState } from "ducjs";
import { convertPdfToSvg, type SvgDocument } from "./pdf2svg";

export type { SvgDocument };

export interface DucDocumentSource {
  readDocumentState(): ExportedDataState | Promise<ExportedDataState>;
}

export type DucSvgSource = ExportedDataState | DucDocumentSource;

/** Runs the WebAssembly steps of `ducToSvg` elsewhere, for example natively. */
export interface DucSvgConverters {
  pdf?: DucPdfConverter;
  svg?: (pdfData: Uint8Array) => Promise<string>;
}

/**
 * Convert a DUC document state/source to SVG pages.
 * Uses ducpdf to convert DUC to PDF, then pdf2svg to convert PDF to SVG.
 */
export const ducToSvg = async (
  source: DucSvgSource,
  options?: ConversionOptions,
  converters: DucSvgConverters = {},
): Promise<SvgDocument> => {
  const { data: pdfBytes } = await convertDucToPdf(source as never, options, false, converters.pdf);

  const svgDocument = await convertPdfToSvg(pdfBytes, converters.svg);

  return svgDocument;
};
