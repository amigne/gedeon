// Documents fictifs générés à la volée (aucune donnée réelle).

/**
 * QR-code d'une QR-facture fictive (exemple des directives SIX), une ligne de modules par
 * chaîne, en hexadécimal (premier module : bit de poids fort). Version 14 et masque 6 :
 * Gedeon, de lui-même, dessinerait ce contenu autrement (issue #115).
 */
const QR_BILL = `
	fe87b81e7662dddabf8 82b76a278d78e38a208 ba8ad93592deb5842e8 ba408b80888edddf2e8
	baa867f9bd9feb05ae8 822e358f29f8b58a208 feaaaaaaaaaaaaaabf8 006f508a0628a38f800
	9fc2c0ff29ffd1e9cb8 e55465323ba68a8a6a8 c6631d4b8e3cf25f680 80de84305e07243abb0
	f71d56fdd54cd211720 cceca254705852df468 82efb5036db69360248 648c5e7a2b222b89ad0
	eb60ad3b9f2febda3d8 c58541c6b0fb5c65810 67c8e43bbb3997bbbf8 5446089dac3ee09e3d0
	ead83abcd032061baa8 a54e7d466229988e2b8 eb508565049412964f8 609df94729aa1f12c70
	2f9f0ff9f9efab3afe8 88e4558abf48c0348c0 1a9340af49aa91a5ac8 78cd148eeea8dfdb888
	4fd115fd20efd8b8f88 41e30f94f249ca69be0 66a73326225f5445fc8 1dbb517edb7ee38cd78
	d70960776fd8d3e5fd8 a0c2a0cb9bbe0889aa0 ef039fdcdd16b6da8b8 5915755e6d7a60d6e38
	7a2f03f1cc1a8888e38 c96fccef4270be53318 8297006f7cd260d6448 18f0d733a2a9aaaab58
	f7c2a8c297abbe535f8 08fcd787386bac1a8b8 2ad78e82baad7ffed20 819679bc68d18964580
	ffc89ef94f0fc82cfb0 088a348d44d893228d8 4a917bafdb7aeb7faf8 28e3868f3168ad3a8c8
	eff7aafaabaf9511ff8 40d315b216aa529aa98 4f984f3728f67bc4b28 28ea1f45d54618336b0
	1b95647df94ee2dae98 356ef750ce9129e4bb0 5be922df7f6d1fbb110 a561eeba9f2cc89e048
	da028ac90daf161bc28 187e433dbbbe1c88ab8 1a3dae94dd12be19dc0 3d6242f038a31681c30
	f2ba6e1c0041bbabfe8 fc85290506bfc834440 d723a322d662556d3c0 189c09cbffe9b80b968
	8b81eefab93fbe59f98 00956b8f69e8bd1b8f0 fe8842abfb9affffac8 8297bd8d8a788d628e0
	bac842f8f61fac1bfc8 bac1d91c00237776228 ba575e07629c0d606b8 8264647f74798e393b8
	fee62a5a99677777fe8
`.trim().split(/\s+/);

/** Modules noirs du QR-code de `qrBillPdf`, « x y », dans l'ordre de lecture. */
export const qrBillModules: string[] = QR_BILL.flatMap((row, y) =>
	QR_BILL.map((_, x) => x)
		.filter((x) => (parseInt(row[x >> 2], 16) >> (3 - (x % 4))) & 1)
		.map((x) => `${x} ${y}`)
);

/** Facture fictive d'une page avec sa QR-facture : code de 46 mm et croix suisse. */
export function qrBillPdf(lines: string[]): Buffer {
	const side = (46 / 25.4) * 72;
	const m = side / QR_BILL.length;
	const [left, top] = [200, 320];
	const box = (x: number, y: number, w: number, h: number) =>
		`${x.toFixed(3)} ${y.toFixed(3)} ${w.toFixed(3)} ${h.toFixed(3)} re f`;
	const centered = (w: number, h: number) => box(left + (side - w) / 2, top - (side + h) / 2, w, h);
	const cross = (side * 6) / 46;
	return textPdf(lines, [
		'0 g',
		...qrBillModules.map((xy) => {
			const [x, y] = xy.split(' ').map(Number);
			return box(left + x * m, top - (y + 1) * m, m, m);
		}),
		'1 g',
		centered((side * 7) / 46, (side * 7) / 46),
		'0 g',
		centered(cross, cross),
		'1 g',
		centered((cross * 20) / 32, (cross * 6) / 32),
		centered((cross * 6) / 32, (cross * 20) / 32),
		'0 g'
	]);
}

/**
 * PDF d'une page dont la couche texte contient `lines` (extraite par pdftotext), précédée
 * des instructions de dessin `drawing`.
 */
export function textPdf(lines: string[], drawing: string[] = []): Buffer {
	const escape = (s: string) => s.replace(/\\/g, '\\\\').replace(/\(/g, '\\(').replace(/\)/g, '\\)');
	const stream = [
		...drawing,
		'BT',
		'/F1 14 Tf',
		'72 760 Td',
		'18 TL',
		...lines.map((l) => `(${escape(l)}) Tj T*`),
		'ET'
	].join('\n');
	const objects = [
		'<< /Type /Catalog /Pages 2 0 R >>',
		'<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
		'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>',
		'<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>',
		`<< /Length ${Buffer.byteLength(stream, 'latin1')} >>\nstream\n${stream}\nendstream`
	];
	let body = '%PDF-1.4\n';
	const offsets: number[] = [];
	objects.forEach((o, i) => {
		offsets.push(Buffer.byteLength(body, 'latin1'));
		body += `${i + 1} 0 obj\n${o}\nendobj\n`;
	});
	const xref = Buffer.byteLength(body, 'latin1');
	body += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`;
	for (const off of offsets) body += `${String(off).padStart(10, '0')} 00000 n \n`;
	body += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
	return Buffer.from(body, 'latin1');
}

/** Identifiant unique pour isoler les données d'un scénario. */
export function unique(prefix: string): string {
	return `${prefix}${Date.now().toString(36)}${Math.floor(Math.random() * 1e6).toString(36)}`;
}

/**
 * Date `days` jours après aujourd'hui (AAAA-MM-JJ), « aujourd'hui » étant pris dans le
 * fuseau `timeZone` de l'application et du navigateur, et non dans celui du lanceur de
 * tests (UTC dans le conteneur) : autour de minuit, les deux ne sont pas le même jour.
 */
export function dayInZone(days: number, timeZone: string): string {
	const today = new Intl.DateTimeFormat('en-CA', { timeZone }).format(new Date());
	const d = new Date(`${today}T00:00:00Z`);
	d.setUTCDate(d.getUTCDate() + days);
	return d.toISOString().slice(0, 10);
}
