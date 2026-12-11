# ducpdf

<p align="center">
  <br/>
  <a href="https://duc.ducflair.com" target="_blank"><img width="256px" src="https://cdn.jsdelivr.net/gh/ducflair/assets@main/src/duc/duc-extended.png" /></a>
  <p align="center">PDF Adapter for the .duc project-state format</p>
  <p align="center" style="align: center;">
    <a href="https://www.npmjs.com/package/ducpdf"><img src="https://shields.io/badge/NPM-cc3534?logo=Npm&logoColor=white&style=round-square" alt="NPM" /></a>
    <a href="https://www.npmjs.com/package/ducpdf"><img src="https://img.shields.io/npm/v/ducpdf/latest?style=round-square&label=latest%20stable" alt="NPM ducpdf@latest release" /></a>
    <a href="https://www.npmtrends.com/ducpdf"><img src="https://img.shields.io/npm/dm/ducpdf?style=round-square&color=salmon" alt="Downloads" /></a>
  </p>
</p>

`ducpdf` is a lightweight adapter for rendering `duc` documents to PDF. It's built on top of `ducjs` and focuses on accurate, standards-compliant PDF output for professional document sharing and printing.

- Convert duc files to PDF documents
- Strongly typed with TypeScript
- Cross-platform support (Node.js and browser)

## Documentation

For detailed documentation, including all available types and utility functions, visit our [Documentation](https://duc.ducflair.com).

## Native hosts

The package also ships Rust sources for hosts that compile natively depending on it by path:

- `native/`: the source-document crate (`duc-source-document`).
- `native-canvas/`: the canvas compiler (`CanvasSession`) built from the same sources as the
  bundled WebAssembly, with a copy of ducrs. `bun run build:native` generates it, and `npm pack`
  regenerates it before publishing. It is not committed.

`convertDucToPdf(source, options, debugMode, convert)` accepts a converter for its single
WebAssembly call. A native host runs duc2pdf's `convert_exported_data_to_pdf_payload` with the
same arguments and returns its bytes unchanged, so preparation, fonts and error handling stay
identical.

## Tools

- [Playground](https://scopture.com/w/hollow): Experiment with the `duc` format in a live environment.
- [Documentation](https://duc.ducflair.com): Comprehensive guides and API references.

## Contributing

Feel free to open an issue or contact us at [Ducflair Support](https://www.ducflair.com/support).

## License

This project is licensed under the MIT License. See the [LICENSE](./LICENSE) file for more details.
