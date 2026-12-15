// Documents fictifs générés à la volée (aucune donnée réelle).

/** PDF d'une page dont la couche texte contient `lines` (extraite par pdftotext). */
export function textPdf(lines: string[]): Buffer {
	const escape = (s: string) => s.replace(/\\/g, '\\\\').replace(/\(/g, '\\(').replace(/\)/g, '\\)');
	const stream = [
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
