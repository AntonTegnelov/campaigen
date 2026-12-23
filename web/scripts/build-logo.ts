// Makes every other version of the logo from its reference, src/lib/assets/logo.svg.
// Run with `pnpm logo` after changing the reference, and commit what it writes.
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { Resvg } from '@resvg/resvg-js';

const web = new URL('../', import.meta.url);
const brand = new URL('../../brand/', import.meta.url);

const reference = readFileSync(new URL('src/lib/assets/logo.svg', web), 'utf8');
const path = /<path d="([^"]+)"\/>/.exec(reference)?.[1];
if (path === undefined) throw new Error('src/lib/assets/logo.svg holds no path');

const svg = (body: string): string =>
	`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512">${body}</svg>\n`;

/** The white logo on a black square whose corners have the given radius. */
const icon = (radius: number): string =>
	svg(
		`<rect width="512" height="512" rx="${String(radius)}"/><path fill="#fff" transform="translate(60 67)scale(.73)" d="${path}"/>`
	);

const png = (source: string, size: number): Buffer =>
	new Resvg(source, { fitTo: { mode: 'width', value: size }, font: { loadSystemFonts: false } })
		.render()
		.asPng();

/** An .ico file holding one PNG image per size. */
function ico(source: string, sizes: number[]): Buffer {
	const images = sizes.map((size) => png(source, size));
	const header = Buffer.alloc(6 + 16 * sizes.length);
	header.writeUInt16LE(1, 2);
	header.writeUInt16LE(sizes.length, 4);
	let offset = header.length;
	sizes.forEach((size, index) => {
		const image = images[index];
		const entry = 6 + 16 * index;
		header.writeUInt8(size, entry);
		header.writeUInt8(size, entry + 1);
		header.writeUInt16LE(1, entry + 4);
		header.writeUInt16LE(32, entry + 6);
		header.writeUInt32LE(image.length, entry + 8);
		header.writeUInt32LE(offset, entry + 12);
		offset += image.length;
	});
	return Buffer.concat([header, ...images]);
}

const white = svg(`<path fill="#fff" d="${path}"/>`);
const rounded = icon(116);
// Phones and app stores cut the corners themselves.
const square = icon(0);

writeFileSync(new URL('src/lib/assets/favicon.svg', web), rounded);
writeFileSync(new URL('static/favicon.ico', web), ico(rounded, [16, 32, 48]));
writeFileSync(new URL('static/apple-touch-icon.png', web), png(square, 180));

mkdirSync(brand, { recursive: true });
writeFileSync(new URL('logo-black.svg', brand), reference);
writeFileSync(new URL('logo-white.svg', brand), white);
writeFileSync(new URL('logo-black.png', brand), png(reference, 2048));
writeFileSync(new URL('logo-white.png', brand), png(white, 2048));
writeFileSync(new URL('icon-rounded.svg', brand), rounded);
writeFileSync(new URL('icon-rounded.png', brand), png(rounded, 1024));
writeFileSync(new URL('icon-square.png', brand), png(square, 1024));
