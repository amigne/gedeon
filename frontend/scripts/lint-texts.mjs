// Refuse les textes d'interface écrits en dur (issue #138) et vérifie les catalogues.
//
//   pnpm run lint:texts
//
// 1. Balisage : aucun texte ni attribut lisible (title, placeholder, aria-label…) en dur.
// 2. Code : aucune chaîne qui ressemble à du texte (majuscule initiale, accent, espace
//    typographique). Exception ponctuelle : commentaire `texte-ok` sur la ligne.
// 3. Catalogues : mêmes clés, mêmes paramètres et aucune clé inutilisée.
// 4. Audit log: every action recorded by the server has a label.
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { parse } from 'svelte/compiler';
import ts from 'typescript';

const root = new URL('..', import.meta.url).pathname;
const src = join(root, 'src');
const READABLE = new Set(['title', 'placeholder', 'alt', 'label', 'aria-label', 'aria-description', 'aria-valuetext']);
/** Mots qui ne se traduisent pas. */
const NAMES = new Set(['Gedeon', 'IBAN', 'AGPL-3.0']);
/** Chaînes techniques à majuscule : en-têtes HTTP, touches du clavier. */
const TECHNICAL = /^(Accept|Content-Type|X-CSRF-Token|Escape|Enter|Home|End|Tab|Arrow(Up|Down|Left|Right)|Files|AbortError|[A-Z]{3,}(_[A-Z]+)*)$/;

const problems = [];
const report = (file, line, message) => problems.push(`${file.slice(root.length)}:${line} ${message}`);
const letters = (s) => /\p{L}{2}/u.test(s);
const looksLikeText = (s) =>
	letters(s) && !TECHNICAL.test(s.trim()) && !NAMES.has(s.trim()) &&
	(/[À-ÿ’«»…]/.test(s) || /^\s*\p{Lu}\p{Ll}/u.test(s) || /\p{Ll}\s+\p{Ll}+\s+\p{Ll}/u.test(s) && /[.:?!]$/.test(s.trim()));

function checkCode(file, code, firstLine = 1) {
	const tree = ts.createSourceFile(file, code, ts.ScriptTarget.Latest, true);
	const lines = code.split('\n');
	const visit = (n) => {
		if (ts.isImportDeclaration(n) || ts.isExportDeclaration(n) || ts.isLiteralTypeNode(n)) return;
		if (ts.isStringLiteralLike(n) || n.kind === ts.SyntaxKind.TemplateHead || n.kind === ts.SyntaxKind.TemplateMiddle || n.kind === ts.SyntaxKind.TemplateTail) {
			const line = tree.getLineAndCharacterOfPosition(n.getStart()).line;
			if (looksLikeText(n.text) && !lines[line].includes('texte-ok')) {
				report(file, firstLine + line, `chaîne en dur : ${JSON.stringify(n.text)}`);
			}
		}
		ts.forEachChild(n, visit);
	};
	visit(tree);
}

function checkSvelte(file, code) {
	const lineOf = (pos) => code.slice(0, pos).split('\n').length;
	const ast = parse(code, { modern: true, filename: file });
	for (const script of [ast.module, ast.instance]) {
		if (script) checkCode(`${file}`, code.slice(script.content.start, script.content.end), lineOf(script.content.start));
	}
	const raw = (pos, text) => {
		const t = text.trim();
		if (letters(t) && !NAMES.has(t)) report(file, lineOf(pos), `texte en dur : ${JSON.stringify(t.replace(/\s+/g, ' '))}`);
	};
	const allowed = (pos) => code.split('\n')[lineOf(pos) - 1].includes('texte-ok');
	const visit = (n) => {
		if (!n || typeof n !== 'object') return;
		if (Array.isArray(n)) return n.forEach(visit);
		switch (n.type) {
			case 'Comment':
				return;
			case 'Text':
				return raw(n.start, n.data);
			case 'Attribute': {
				const parts = Array.isArray(n.value) ? n.value : [n.value];
				for (const p of parts) {
					if (p?.type === 'Text') {
						if (READABLE.has(n.name)) raw(p.start, p.data);
					} else visit(p);
				}
				return;
			}
			case 'Literal':
				if (typeof n.value === 'string' && looksLikeText(n.value) && !allowed(n.start)) report(file, lineOf(n.start), `chaîne en dur : ${JSON.stringify(n.value)}`);
				return;
			case 'TemplateElement':
				if (looksLikeText(n.value.cooked ?? '') && !allowed(n.start)) report(file, lineOf(n.start), `chaîne en dur : ${JSON.stringify(n.value.cooked)}`);
				return;
		}
		for (const [k, v] of Object.entries(n)) if (k !== 'parent' && k !== 'metadata' && !k.endsWith('omments')) visit(v);
	};
	visit(ast.fragment);
}

let allCode = '';
for (const entry of readdirSync(src, { recursive: true, withFileTypes: true })) {
	const file = join(entry.parentPath, entry.name);
	if (!entry.isFile() || file.includes('/paraglide/')) continue;
	if (!/\.(svelte|ts)$/.test(file) || file.endsWith('.d.ts')) continue;
	const code = readFileSync(file, 'utf8');
	allCode += code;
	if (file.endsWith('.svelte')) checkSvelte(file, code);
	else checkCode(file, code);
}

const catalog = (l) => JSON.parse(readFileSync(join(root, `messages/${l}.json`), 'utf8'));
const [fr, en] = [catalog('fr'), catalog('en')];
const params = (msg) => {
	const text = typeof msg === 'string' ? msg : JSON.stringify(msg);
	return [...new Set([...text.matchAll(/(?<!\\)\{(\w+)\}/g)].map((x) => x[1]))].sort().join();
};
const empty = (msg) => (typeof msg === 'string' ? !msg.trim() : msg.some((v) => Object.values(v.match).some((t) => !t.trim())));
for (const k of new Set([...Object.keys(fr), ...Object.keys(en)])) {
	const at = (l, why) => problems.push(`messages/${l}.json : « ${k} » ${why}`);
	if (k === '$schema') continue;
	if (!(k in en)) at('en', 'manque');
	else if (!(k in fr)) at('fr', 'manque');
	else {
		if (params(fr[k]) !== params(en[k])) at('en', `n'a pas les mêmes paramètres que le français (${params(fr[k])} / ${params(en[k])})`);
		if (empty(fr[k])) at('fr', 'est vide');
		if (empty(en[k])) at('en', 'est vide');
	}
	if (!new RegExp(`\\bm\\.${k}\\b`).test(allCode)) at('fr', "n'est pas utilisée");
}

// Every action recorded in the audit log has a label. The actions are the string literals of the
// server that look like one; file and header names in the tests look alike.
const crates = join(root, '../crates');
const labelled = readFileSync(join(src, 'lib/auditLabels.ts'), 'utf8');
const families = [...new Set([...labelled.matchAll(/'([a-z]+)\.[a-z_]+'/g)].map((x) => x[1]))].join('|');
const NOT_ACTIONS = /\.(pdf|txt|png|jpg|json|html|mailfrom)$/;
for (const entry of readdirSync(crates, { recursive: true, withFileTypes: true })) {
	if (!entry.isFile() || !entry.name.endsWith('.rs') || entry.name === 'api_tests.rs') continue;
	const code = readFileSync(join(entry.parentPath, entry.name), 'utf8');
	for (const [, action] of code.matchAll(new RegExp(`"((?:${families})\\.[a-z_]+)"`, 'g')))
		if (!NOT_ACTIONS.test(action) && !labelled.includes(`'${action}'`))
			problems.push(`src/lib/auditLabels.ts : « ${action} » (${entry.name}) manque`);
}

if (problems.length) {
	console.error(problems.join('\n'));
	console.error(`\n${problems.length} problème(s).`);
	process.exit(1);
}
console.log(`Textes : rien en dur ; ${Object.keys(fr).length} messages en français et en anglais.`);
