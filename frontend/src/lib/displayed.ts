/** Values of a document that a confirmation makes final. */
export interface FinalValues {
	category_id?: string | null;
	correspondent_id?: string | null;
	document_date?: string | null;
	tag_ids: string[];
	fields: Record<string, unknown>;
}

const orNull = (v: unknown) => (v === '' || v === undefined ? null : v);
const same = (a: unknown, b: unknown) => JSON.stringify(orNull(a)) === JSON.stringify(orNull(b));

/**
 * The values the user saw when confirming, sent with the confirmation so that nothing else
 * becomes final (issue #338). `base`: what the page had loaded; `mine`: what it showed, input
 * included; `saved`: the document once the input is saved. The input is taken from `saved`,
 * because the server normalizes it ("100" becomes "100.00").
 */
export function displayedValues(base: FinalValues, mine: FinalValues, saved: FinalValues): FinalValues {
	const pick = (k: 'category_id' | 'correspondent_id' | 'document_date') =>
		(orNull(same(mine[k], base[k]) ? mine[k] : saved[k]) as string | null);
	const fields: Record<string, unknown> = {};
	for (const k of new Set([...Object.keys(base.fields), ...Object.keys(mine.fields)])) {
		const v = orNull(same(mine.fields[k], base.fields[k]) ? mine.fields[k] : saved.fields[k]);
		if (v !== null) fields[k] = v;
	}
	return {
		category_id: pick('category_id'),
		correspondent_id: pick('correspondent_id'),
		document_date: pick('document_date'),
		tag_ids: [...mine.tag_ids],
		fields
	};
}
