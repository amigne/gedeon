<script lang="ts">
	import { onDestroy, tick, untrack } from 'svelte';
	import { MediaQuery } from 'svelte/reactivity';
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import {
		ApiError,
		api,
		listUrl,
		ask,
		askText,
		catalog,
		displayedValues,
		errorMessage,
		formatDate,
		formatDay,
		formatDollars,
		formatIban,
		formatNumber,
		formatSize,
		m,
		query,
		queue,
		session,
		SplitTool,
		statusLabels,
		texts,
		type AiStatus,
		type Candidate,
		type DocumentDetail,
		type DocumentPage,
		type Field,
		type Folder,
		type FolderDetail,
		type SplitResult,
		type Tag,
		type UploadResult,
		EmailDialog,
		QrPayDialog,
		dialog,
		DocumentDeadlines,
		FoldCard,
		RereadPanel
	} from '#lib';

	// Fixe : la page crée une instance par document. Une action lancée ici garde donc son
	// document, même si l'on passe au suivant avant la réponse.
	const id = page.params.id as string;
	let alive = true;
	onDestroy(() => (alive = false));
	let canWrite = $derived(session.user?.role !== 'reader');
	let isAdmin = $derived(session.user?.role === 'admin');

	// Layout suited to phones (#365): small screens, and touch screens up to 900 px wide. A narrow
	// window on a computer keeps the embedded viewer.
	const phone = new MediaQuery('(max-width: 600px), ((max-width: 900px) and (pointer: coarse))');
	let messages = $state<HTMLElement>();
	/** On a phone, the result of an action is shown above the form, maybe out of the screen. */
	async function revealMessages() {
		await tick();
		if (phone.current && (error || notice)) messages?.scrollIntoView({ block: 'nearest' });
	}

	// Mode « classement enchaîné » (?file=unconfirmed) ou « contrôle » (?file=sample).
	let mode = $derived.by(() => {
		const value = page.url.searchParams.get('file');
		return queue.isQueueMode(value) ? value : null;
	});
	let remaining = $state<number | null>(null);
	$effect(() => {
		const current = mode;
		remaining = null;
		if (current) queue.next(current).then((r) => (remaining = r.remaining)).catch(() => {});
	});

	async function goNext(skipCurrent: boolean) {
		if (!mode) return;
		if (skipCurrent) queue.skip(mode, id);
		let r: Awaited<ReturnType<typeof queue.next>>;
		try {
			r = await queue.next(mode, id);
		} catch (e) {
			error = m.doc_next_failed({ reason: errorMessage(e) });
			return;
		}
		if (!alive) return;
		if (r.id) goto(queue.queueUrl(mode, r.id));
		else goto(`/documents${query({ status: mode, done: mode })}`);
	}

	async function fileAndNext() {
		// Saisie faite pendant l'enregistrement : on reste, elle n'est pas perdue (issue #200).
		if ((await save(true)) && alive && !dirty) await goNext(false);
	}

	function queueKey(e: KeyboardEvent) {
		if (mode && !readonly && (e.ctrlKey || e.metaKey) && e.key === 'Enter') {
			// Touche maintenue, enregistrement en cours, document pas encore affiché ou boîte
			// ouverte : rien (issue #198).
			if (e.repeat || saving || !doc || splitting || emailOpen || qrOpen || dialog.current) return;
			e.preventDefault();
			fileAndNext();
		}
	}

	let doc = $state<DocumentDetail | null>(null);
	let emailOpen = $state(false);
	let qrOpen = $state(false);
	let error = $state('');
	let notice = $state('');
	let saving = $state(false);
	let selectedFile = $state<string | null>(null);

	// Formulaire d'édition (copie locale du document).
	let form = $state({
		title: '',
		category_id: '',
		correspondent_id: '',
		document_date: '',
		notes: '',
		tag_ids: [] as string[],
		fields: {} as Record<string, unknown>
	});

	const formOf = (d: DocumentDetail) => ({
		title: d.title,
		category_id: d.category_id ?? '',
		correspondent_id: d.correspondent_id ?? '',
		document_date: d.document_date ?? '',
		notes: d.notes,
		tag_ids: [...d.tag_ids],
		fields: Object.fromEntries(d.fields.map((f) => [f.field_id, f.value])) as Record<string, unknown>
	});

	/** Affiche `d` ; le formulaire reprend ses valeurs, saisie en cours comprise. */
	function fill(d: DocumentDetail) {
		doc = d;
		// Valeur absente du catalogue chargé (correspondant créé automatiquement…) :
		// catalogue rechargé pour l'afficher.
		if (
			(d.correspondent_id && !catalog.correspondent(d.correspondent_id)) ||
			(d.category_id && !catalog.category(d.category_id)) ||
			d.tag_ids.some((t) => !catalog.tag(t))
		)
			catalog.load(true);
		form = formOf(d);
		if (!d.files.some((f) => f.id === selectedFile)) selectedFile = d.files[0]?.id ?? null;
		baseline = keyOf(form);
	}

	/** Contenu du formulaire, à comparer ; un champ vide vaut un champ absent. */
	function keyOf(f: typeof form): string {
		const filled = Object.entries(f.fields).filter(([, v]) => v !== null && v !== undefined && v !== '');
		return JSON.stringify({ ...f, fields: Object.fromEntries(filled) });
	}

	/**
	 * Affiche `d` sans perdre la saisie en cours : chaque champ modifié et pas encore
	 * enregistré est gardé, les autres prennent la valeur du serveur.
	 */
	function refresh(d: DocumentDetail, saved = false) {
		// Relecture pendant l'enregistrement : la réponse de celui-ci suffit (issue #230).
		if (saving && !saved) return;
		if (!dirty) return fill(d);
		const base = JSON.parse(baseline) as ReturnType<typeof formOf>;
		const mine = $state.snapshot(form) as ReturnType<typeof formOf>;
		fill(d);
		const key = (v: unknown) => JSON.stringify(v === '' ? null : (v ?? null));
		const same = (a: unknown, b: unknown) => key(a) === key(b);
		for (const k of ['title', 'category_id', 'correspondent_id', 'document_date'] as const)
			if (mine[k] !== base[k]) form[k] = mine[k];
		// Notes complétées par le serveur (fusion) : la suite s'ajoute à la saisie.
		if (mine.notes !== base.notes && mine.notes !== d.notes)
			form.notes = d.notes.startsWith(base.notes.trimEnd())
				? mine.notes + d.notes.slice(base.notes.trimEnd().length)
				: mine.notes;
		form.tag_ids = [
			...form.tag_ids.filter((t) => mine.tag_ids.includes(t) || !base.tag_ids.includes(t)),
			...mine.tag_ids.filter((t) => !base.tag_ids.includes(t) && !form.tag_ids.includes(t))
		];
		for (const [k, v] of Object.entries(mine.fields)) if (!same(v, base.fields[k])) form.fields[k] = v;
	}

	// --- Valeurs candidates (F-64) : la valeur retenue est déjà celle du document ;
	// les autres candidats se choisissent d'un clic, l'enregistrement les rend finals. ---
	let baseline = $state('');
	let dirty = $derived(doc !== null && keyOf(form) !== baseline);
	type FieldView = DocumentDetail['candidates']['fields'][number];
	type Option = FieldView['options'][number];
	function viewOf(field: Candidate['field'], fid?: string): FieldView | undefined {
		return doc?.candidates.fields.find((f) => f.field === field && (f.field_id ?? null) === (fid ?? null));
	}
	function optionLabel(field: Candidate['field'], fid: string | undefined, o: Option): string {
		if (o.new_correspondent) return texts.candidates.newCorrespondent(o.new_correspondent.name);
		const v = o.value;
		if (v === null || v === undefined || v === '') return texts.candidates.none;
		if (field === 'category') return catalog.category(String(v))?.name ?? '?';
		if (field === 'correspondent') return catalog.correspondent(String(v))?.name ?? '?';
		if (field === 'date') return formatDay(String(v));
		if (field === 'tag') return (fid && catalog.tag(fid)?.name) || '?';
		if (typeof v === 'boolean') return v ? m.common_yes() : m.common_no();
		return String(v);
	}
	const percent = (score: number) => m.doc_percent({ n: formatNumber(Math.round(score * 100)) });
	const sourcesOf = (o: Option) => o.sources.map((x) => texts.sources[x] ?? x).join(' + ');
	/** Le candidat est la valeur actuelle du formulaire. */
	function isCurrent(field: Candidate['field'], fid: string | undefined, o: Option): boolean {
		if (o.new_correspondent) return false;
		const v = o.value ?? null;
		if (field === 'category') return (form.category_id || null) === v;
		if (field === 'correspondent') return (form.correspondent_id || null) === v;
		if (field === 'date') return (form.document_date || null) === v;
		if (field === 'custom' && fid) return JSON.stringify(form.fields[fid] ?? null) === JSON.stringify(v);
		return false;
	}
	async function choose(field: Candidate['field'], fid: string | undefined, o: Option) {
		if (o.new_correspondent) {
			await createCorrespondent(o.new_correspondent);
			return;
		}
		const v = o.value ?? null;
		if (field === 'category') form.category_id = (v as string) ?? '';
		else if (field === 'correspondent') form.correspondent_id = (v as string) ?? '';
		else if (field === 'date') form.document_date = (v as string) ?? '';
		else if (field === 'custom' && fid) form.fields = { ...form.fields, [fid]: v };
	}
	/** Étiquettes proposées sous 50 % (ou retirées du formulaire), à ajouter d'un clic. */
	let proposedTags = $derived.by(() =>
		(doc?.candidates.fields ?? [])
			.filter((f) => f.field === 'tag' && f.field_id && !form.tag_ids.includes(f.field_id) && catalog.tag(f.field_id))
			.map((f) => ({ id: f.field_id!, option: f.options.find((o) => o.value === true) }))
			.filter((t): t is { id: string; option: Option } => !!t.option)
	);
	/** Champs du minimum qui empêchent l'auto-confirmation. */
	let blocking = $derived(
		(doc?.candidates.blocking ?? []).map((b) =>
			b.field === 'custom' && b.field_id
				? (catalog.field(b.field_id)?.name ?? texts.fields.custom)
				: (texts.fields[b.field] ?? b.field)
		)
	);
	/** Propositions remplacées (candidats caducs), de la plus récente à la plus ancienne. */
	let history = $derived(
		(doc?.candidates.candidates ?? [])
			.filter((c) => c.stale_at)
			.sort((a, b) => (b.stale_at ?? '').localeCompare(a.stale_at ?? ''))
	);
	function candidateLabel(c: Candidate): string {
		return optionLabel(c.field, c.field_id, {
			value: c.value,
			new_correspondent: c.new_correspondent,
			score: c.confidence,
			sources: [c.source]
		});
	}

	async function load() {
		try {
			const [d] = await Promise.all([api.get<DocumentDetail>(`/documents/${id}`), catalog.load()]);
			refresh(d);
			error = '';
		} catch (e) {
			error = errorMessage(e);
		}
	}

	// Pendant le traitement, la fiche se met à jour ; les saisies en cours ne sont pas écrasées.
	// `attempt`: the next check is scheduled even if this one failed or changed nothing.
	let attempt = $state(0);
	$effect(() => {
		void attempt;
		if (doc?.processing !== 'pending') return;
		const t = setTimeout(async () => {
			try {
				const d = await api.get<DocumentDetail>(`/documents/${id}`);
				if (d.processing !== 'pending' && dirty) notice = m.doc_processing_done();
				refresh(d);
			} catch {
				/* tried again below */
			}
			attempt++;
		}, 3000);
		return () => clearTimeout(t);
	});

	async function reprocess() {
		await act(api.post(`/documents/${id}/reprocess`), m.doc_processing_restarted());
	}

	$effect(() => {
		catalog.load().catch((e) => (error = errorMessage(e)));
	});
	$effect(() => {
		untrack(load);
	});

	let file = $derived(doc?.files.find((f) => f.id === selectedFile) ?? null);
	let fileUrl = $derived(file ? `/api/v1/documents/${id}/files/${file.id}/content` : '');
	// Aperçu : la version OCR (texte sélectionnable, TIFF multipage, HEIC) ou le rendu
	// PDF d'un fichier texte si elle existe ; à défaut, la miniature pour les formats que
	// le navigateur n'affiche pas.
	let preview = $derived.by(() => {
		if (!file) return null;
		const m = file.mime_type;
		if (['image/jpeg', 'image/png', 'image/webp', 'image/gif'].includes(m)) return { kind: 'img', url: fileUrl };
		if (file.ocr_name) return { kind: 'frame', url: `${fileUrl}?version=ocr` };
		// Pendant le traitement (juste après une découpe, par exemple), la version OCR
		// n'existe pas encore : « Aperçu en préparation… » plutôt qu'un cadre cassé.
		// Le cadre s'affiche à la fin du traitement (issue #86).
		if (doc?.processing === 'pending') return null;
		if (m === 'application/pdf' || m === 'text/plain') return { kind: 'frame', url: fileUrl };
		if (file.has_thumbnail) return { kind: 'thumb', url: `/api/v1/documents/${id}/files/${file.id}/thumbnail` };
		return null;
	});
	// Phone: the thumbnail identifies the document, and opens the whole file in a new tab.
	let openUrl = $derived(
		preview && preview.kind !== 'thumb'
			? preview.url
			: file && ['application/pdf', 'text/plain'].includes(file.mime_type)
				? fileUrl
				: ''
	);
	let thumbUrl = $derived(file?.has_thumbnail ? `/api/v1/documents/${id}/files/${file.id}/thumbnail` : '');
	// « ← Documents » : la liste telle qu'on l'a quittée (issue #89).
	const backUrl = listUrl();
	let zipUrl = $derived(`/api/v1/documents/archive?ids=${id}`);
	let qr = $derived(doc?.extracted?.qr_bill ?? null);
	let readonly = $derived(!canWrite || !!doc?.deleted_at);

	// Champs : ceux de la catégorie choisie, puis ceux déjà renseignés hors catégorie.
	let shownFields = $derived.by(() => {
		const cat = catalog.category(form.category_id || null);
		const list: { field: Field; required: boolean }[] = [];
		for (const cf of cat?.fields ?? []) {
			const f = catalog.field(cf.field_id);
			if (f) list.push({ field: f, required: cf.required });
		}
		for (const fid of Object.keys(form.fields)) {
			if (!list.some((x) => x.field.id === fid)) {
				const f = catalog.field(fid);
				if (f) list.push({ field: f, required: false });
			}
		}
		return list;
	});

	/** Choix d'une liste, avec la valeur du document si elle n'en fait plus partie. */
	function choicesOf(field: Field): string[] {
		const choices = field.options.choices ?? [];
		const v = doc?.fields.find((f) => f.field_id === field.id)?.value;
		return typeof v === 'string' && v && !choices.includes(v) ? [v, ...choices] : choices;
	}

	/**
	 * Champs modifiés seulement : ce qu'une autre personne ou le traitement a changé
	 * depuis l'affichage de la fiche n'est pas écrasé (issue #167).
	 */
	function changes(): Record<string, unknown> {
		const base = JSON.parse(baseline) as ReturnType<typeof formOf>;
		const out: Record<string, unknown> = {};
		if (form.title !== base.title) out.title = form.title;
		if (form.notes !== base.notes) out.notes = form.notes;
		for (const k of ['category_id', 'correspondent_id', 'document_date'] as const)
			if (form[k] !== base[k]) out[k] = form[k] || null;
		out.add_tag_ids = form.tag_ids.filter((t) => !base.tag_ids.includes(t));
		out.remove_tag_ids = base.tag_ids.filter((t) => !form.tag_ids.includes(t));
		const fields: Record<string, unknown> = {};
		for (const { field } of shownFields) {
			const v = form.fields[field.id] ?? null;
			const before = base.fields[field.id] ?? null;
			if (JSON.stringify(v === '' ? null : v) !== JSON.stringify(before === '' ? null : before))
				fields[field.id] = v === '' ? null : v;
		}
		out.fields = fields;
		return out;
	}

	let editor = $state<HTMLFormElement>();
	/** Saves; with `confirm`, then confirms the document (final values, status "confirmed"). */
	async function save(confirm = false): Promise<boolean> {
		// A date being typed has an empty value: reported by the browser, not erased (#402).
		if (editor?.reportValidity() === false) return false;
		saving = true;
		error = '';
		notice = '';
		try {
			// What is typed before the answer is kept (issue #200).
			const sent = keyOf(form);
			const base = JSON.parse(baseline) as ReturnType<typeof formOf>;
			const mine = $state.snapshot(form) as ReturnType<typeof formOf>;
			const saved = await api.patch<DocumentDetail>(`/documents/${id}`, changes());
			baseline = sent;
			refresh(saved, true);
			if (confirm) {
				const displayed = displayedValues(base, mine, formOf(saved));
				refresh(await api.post<DocumentDetail>(`/documents/${id}/confirm`, { displayed }), true);
			}
			notice = confirm ? m.doc_confirmed() : m.doc_changes_saved();
			catalog.load(true);
			return true;
		} catch (e) {
			// Values changed since they were displayed: shown, to be confirmed again (issue #338).
			if (e instanceof ApiError && e.code === 'changed') {
				refresh(e.data.document as DocumentDetail, true);
				error = m.doc_confirm_changed();
			} else error = errorMessage(e);
			return false;
		} finally {
			saving = false;
			revealMessages();
		}
	}

	/** Renvoyer à classer : le document repasse « non confirmé », ses valeurs restent. */
	async function unconfirm() {
		await act(api.post(`/documents/${id}/unconfirm`), m.doc_returned());
	}

	function submit(e: SubmitEvent) {
		e.preventDefault();
		save();
	}

	// --- Origine (références externes) ---
	function originGroups(refs: { system: string; external_id: string }[] | undefined): [string, string[]][] {
		// eslint-disable-next-line svelte/prefer-svelte-reactivity -- local, never read again after the return
		const bySystem = new Map<string, string[]>();
		for (const r of refs ?? []) bySystem.set(r.system, [...(bySystem.get(r.system) ?? []), r.external_id]);
		return [...bySystem];
	}
	// --- Classification par l'IA (F-60) ---
	let ai = $state<AiStatus | null>(null);
	let aiBusy = $state(false);
	$effect(() => {
		api
			.get<AiStatus>('/ai/status')
			.then((s) => (ai = s))
			.catch(() => (ai = null));
	});
	async function aiSuggest() {
		error = '';
		notice = '';
		aiBusy = true;
		try {
			const r = await api.post<{ cost_micros: number }>(`/documents/${id}/ai-suggest`, {});
			const d = await api.get<DocumentDetail>(`/documents/${id}`);
			notice = dirty ? m.doc_ai_received_dirty() : m.doc_ai_received({ cost: formatDollars(r.cost_micros, 4) });
			refresh(d);
		} catch (e) {
			// The reload clears the message: shown afterwards.
			await load();
			error = errorMessage(e);
		} finally {
			aiBusy = false;
			revealMessages();
		}
	}
	async function createCorrespondent(n: { name: string; aliases: string[] }) {
		try {
			const c = await api.post<{ id: string }>('/correspondents', { name: n.name, aliases: n.aliases });
			await catalog.load(true);
			form.correspondent_id = c.id;
		} catch (e) {
			error = errorMessage(e);
		}
	}

	// --- Découpage, détachement et fusion ---
	let splitting = $state(false);
	let splitCuts = $state<number[]>([]);
	let canSplit = $derived(
		!!doc && doc.files.length === 1 && doc.files[0].mime_type === 'application/pdf' && (doc.files[0].page_count ?? 0) > 1
	);
	/** The parts take the saved values: unsaved input is saved first, if the user agrees. */
	async function openSplit(cuts: number[]) {
		if (dirty) {
			const ok = await ask({
				title: m.doc_split_unsaved_title(),
				message: m.doc_split_unsaved_message(),
				confirmLabel: m.doc_split_save()
			});
			if (!ok || !(await save()) || dirty) return;
		}
		splitCuts = cuts;
		splitting = true;
	}
	function splitDone(r: SplitResult) {
		if (!alive) return;
		splitting = false;
		if (r.documents[0]) goto(mode ? queue.queueUrl(mode, r.documents[0]) : `/documents/${r.documents[0]}`);
	}

	async function detach(fid: string, name: string) {
		const ok = await ask({
			title: m.doc_detach_title(),
			message: m.doc_detach_message({ name }),
			confirmLabel: m.doc_detach()
		});
		if (!ok) return;
		error = '';
		try {
			const d = await api.post<DocumentDetail>(`/documents/${id}/files/${fid}/detach`);
			await load();
			notice = m.doc_detached({ title: d.title });
		} catch (e) {
			error = errorMessage(e);
		}
		revealMessages();
	}

	let mergeSearch = $state('');
	let mergeResults = $state<DocumentPage['items']>([]);
	let mergeTimer: ReturnType<typeof setTimeout>;
	function searchMerge() {
		clearTimeout(mergeTimer);
		const q = mergeSearch.trim();
		if (q.length < 2) {
			mergeResults = [];
			return;
		}
		mergeTimer = setTimeout(async () => {
			const r = await api.get<DocumentPage>(`/documents${query({ q, limit: 8 })}`);
			mergeResults = r.items.filter((d) => d.id !== id);
		}, 250);
	}
	async function mergeWith(other: DocumentPage['items'][number]) {
		const ok = await ask({
			title: m.doc_merge_title(),
			message: m.doc_merge_message({ title: other.title }),
			confirmLabel: m.doc_merge(),
			danger: true
		});
		if (!ok) return;
		mergeSearch = '';
		mergeResults = [];
		await act(api.post(`/documents/${id}/merge`, { source_ids: [other.id] }), m.doc_merged({ title: other.title }));
	}

	// --- Étiquettes ---
	let tagInput = $state('');
	let tagSuggestions = $derived(
		tagInput.trim()
			? catalog.tags
					.filter(
						(t) =>
							!form.tag_ids.includes(t.id) &&
							t.name.toLowerCase().includes(tagInput.trim().toLowerCase())
					)
					.slice(0, 8)
			: []
	);

	function addTag(t: Tag) {
		if (!form.tag_ids.includes(t.id)) form.tag_ids = [...form.tag_ids, t.id];
		tagInput = '';
	}

	async function createTag() {
		const name = tagInput.trim();
		if (!name) return;
		const existing = catalog.tags.find((t) => t.name.toLowerCase() === name.toLowerCase());
		if (existing) return addTag(existing);
		try {
			const t = await api.post<Tag>('/tags', { name });
			await catalog.load(true);
			addTag(t);
		} catch (e) {
			error = errorMessage(e);
		}
	}

	function tagKey(e: KeyboardEvent) {
		if (e.key === 'Enter') {
			e.preventDefault();
			// Ctrl+Entrée : ajout de l'étiquette seulement, pas « Valider et suivant » (issue #235).
			e.stopPropagation();
			if (tagSuggestions.length === 1) addTag(tagSuggestions[0]);
			else createTag();
		}
	}

	// --- Correspondant créé à la volée ---
	async function newCorrespondent() {
		const name = await askText({
			title: m.doc_new_correspondent(),
			input: { label: m.common_name(), maxlength: 200, placeholder: m.doc_correspondent_placeholder() },
			confirmLabel: m.common_create()
		});
		if (!name) return;
		try {
			const c = await api.post<{ id: string }>('/correspondents', { name });
			await catalog.load(true);
			form.correspondent_id = c.id;
		} catch (e) {
			error = errorMessage(e);
		}
	}

	// --- Fichiers ---
	let fileInput = $state<HTMLInputElement>();
	async function addFiles(files: FileList | null) {
		if (!files?.length) return;
		const fd = new FormData();
		for (const f of Array.from(files)) fd.append('files', f, f.name);
		try {
			const r = await api.upload<UploadResult>(`/documents/${id}/files`, fd);
			if (r.documents[0]) refresh(r.documents[0]);
			const problems = [
				...r.duplicates.map((d) => m.doc_duplicate({ name: d.name, title: d.title })),
				...r.rejected.map((x) => m.doc_rejected_file({ name: x.name, reason: x.reason }))
			];
			error = problems.join(' · ');
		} catch (e) {
			error = errorMessage(e);
		} finally {
			if (fileInput) fileInput.value = '';
			revealMessages();
		}
	}

	async function removeFile(fid: string, name: string) {
		const ok = await ask({
			title: m.doc_remove_file_title(),
			message: m.doc_remove_file_message({ name }),
			confirmLabel: m.common_remove(),
			danger: true
		});
		if (!ok) return;
		await act(api.delete(`/documents/${id}/files/${fid}`), m.doc_file_removed());
	}

	/** Titre d'après le modèle, même si le titre en place a été saisi (issue #91). */
	function generateTitle() {
		// Demandé explicitement : remplace aussi un titre saisi et pas encore enregistré.
		const done = api.post(`/documents/${id}/title/generate`, {}).then(() => {
			if (doc) form.title = doc.title;
		});
		act(done, m.doc_title_generated());
	}

	async function act(p: Promise<unknown>, text: string) {
		error = '';
		try {
			await p;
			notice = text;
			await load();
		} catch (e) {
			error = errorMessage(e);
		}
		revealMessages();
	}

	// --- Corbeille ---
	async function trash() {
		const ok = await ask({
			title: m.doc_trash_title(),
			message: m.doc_trash_message(),
			confirmLabel: m.doc_trash(),
			danger: true
		});
		if (!ok) return;
		await act(api.delete(`/documents/${id}`), m.doc_trashed());
	}
	async function purge() {
		const ok = await ask({
			title: m.doc_purge_title(),
			message: m.doc_purge_message(),
			confirmLabel: m.doc_purge(),
			danger: true
		});
		if (!ok) return;
		try {
			await api.delete(`/documents/${id}/purge`);
			if (alive) goto('/documents?trash=true');
		} catch (e) {
			error = errorMessage(e);
		}
	}

	// --- Dossiers ---
	let folders = $state<Folder[]>([]);
	let folderChoice = $state('');
	$effect(() => {
		if (canWrite) api.get<Folder[]>('/folders').then((f) => (folders = f));
	});
	// Contenu d'un dossier, chargé au premier dépliage.
	let folderContents = $state<Record<string, FolderDetail['documents'] | 'loading' | 'error'>>({});
	async function toggleFolder(e: Event, fid: string) {
		if (!(e.currentTarget as HTMLDetailsElement).open || folderContents[fid]) return;
		folderContents[fid] = 'loading';
		try {
			folderContents[fid] = (await api.get<FolderDetail>(`/folders/${fid}`)).documents;
		} catch {
			folderContents[fid] = 'error';
		}
	}

	async function addToFolder() {
		if (!folderChoice) return;
		await act(
			api.post(`/folders/${folderChoice}/documents`, { document_ids: [id] }),
			m.doc_added_to_folder()
		);
		folderChoice = '';
	}

	// --- Liens ---
	let linkSearch = $state('');
	let linkResults = $state<DocumentPage['items']>([]);
	let linkTimer: ReturnType<typeof setTimeout>;
	function searchLinks() {
		clearTimeout(linkTimer);
		const q = linkSearch.trim();
		if (q.length < 2) {
			linkResults = [];
			return;
		}
		linkTimer = setTimeout(async () => {
			const r = await api.get<DocumentPage>(`/documents${query({ q, limit: 8 })}`);
			linkResults = r.items.filter((d) => d.id !== id && !doc?.links.some((l) => l.document_id === d.id));
		}, 250);
	}
	async function addLink(other: string) {
		linkSearch = '';
		linkResults = [];
		await act(api.post(`/documents/${id}/links`, { document_id: other }), m.doc_link_added());
	}
</script>

<svelte:head>
	<title>{m.common_page_title({ page: doc?.title ?? m.common_document() })}</title>
</svelte:head>

<svelte:window onkeydown={queueKey} />

<div class="fiche" class:phone={phone.current}>
{#if mode}
	<div class="card queue-bar row">
		<strong>{mode === 'unconfirmed' ? m.doc_mode_filing() : m.doc_mode_check()}</strong>
		<span class="muted"
			>{remaining === null
					? ''
					: mode === 'unconfirmed'
						? m.doc_queue_unconfirmed({ n: remaining })
						: m.doc_queue_sample({ n: remaining })}</span
		>
		<span class="spacer"></span>
		<button class="secondary small" onclick={() => goNext(true)} disabled={saving}>{m.doc_skip()}</button>
		<a href="/documents?status={mode}">{m.doc_quit()}</a>
	</div>
{:else}
	<p><a href={backUrl}>{m.doc_back()}</a></p>
{/if}

{#if !phone.current || !doc || splitting}{@render results()}{/if}

{#if doc}
	{#if phone.current}
		<h1>{doc.title}</h1>
		{@render state(doc)}
	{/if}
	{#if doc.deleted_at}
		<div class="card warn row">
			<span>{m.doc_in_trash_since({ date: formatDate(doc.deleted_at) })}</span>
			{#if canWrite}
				<button class="small" onclick={() => act(api.post(`/documents/${id}/restore`), m.doc_restored())}
					>{m.doc_restore()}</button
				>
			{/if}
			{#if isAdmin}
				<button class="danger small" onclick={purge}>{m.doc_purge()}</button>
			{/if}
		</div>
	{/if}

	{#if splitting && doc.files[0]}
		<SplitTool
			documentId={id}
			fileId={doc.files[0].id}
			pages={doc.files[0].page_count ?? 0}
			initialCuts={splitCuts}
			ondone={splitDone}
			oncancel={() => (splitting = false)}
		/>
	{:else}
	<div class="layout">
		<div class="preview">
		<section class="card">
			{#if doc.files.length > 1}
				<div class="tabs">
					{#each doc.files as f, i (f.id)}
						<button class:active={f.id === selectedFile} onclick={() => (selectedFile = f.id)}
							>{i + 1}. {f.original_name}</button
						>
					{/each}
				</div>
			{/if}
			{#if file}
				{#if phone.current}
					{#if openUrl}
						<a class="open-file" href={openUrl} target="_blank" rel="noopener">
							{#if thumbUrl}<img src={thumbUrl} alt={file.original_name} />{/if}
							<span>{m.doc_view_document()}</span>
						</a>
					{:else if thumbUrl}
						<img class="reduced" src={thumbUrl} alt={file.original_name} />
						<p class="muted small">{m.doc_preview_reduced()}</p>
					{:else}
						<p class="muted">{doc.processing === 'pending' ? m.doc_preview_preparing() : m.doc_preview_unavailable()}</p>
					{/if}
				{:else if preview?.kind === 'frame'}
					<iframe src={preview.url} title={file.original_name}></iframe>
				{:else if preview?.kind === 'img'}
					<a href={preview.url} target="_blank" rel="noopener" title={m.doc_full_size()}
						><img src={preview.url} alt={file.original_name} /></a
					>
				{:else if preview?.kind === 'thumb'}
					<img class="reduced" src={preview.url} alt={file.original_name} />
					<p class="muted small">{m.doc_preview_reduced()}</p>
				{:else if doc.processing === 'pending'}
					<p class="muted">{m.doc_preview_preparing()}</p>
				{:else}
					<p class="muted">{m.doc_preview_unavailable()}</p>
				{/if}
				<div class="row file-actions">
					{#if preview && preview.kind !== 'thumb'}
						<a href={preview.url} target="_blank" rel="noopener">{m.doc_open_tab()}</a>
					{/if}
					<a href="{fileUrl}?download=true">{m.doc_download_original()}</a>
					{#if file.ocr_name}
						<a href="{fileUrl}?version=ocr&download=true"
							>{file.mime_type === 'text/plain' ? m.doc_download_pdf() : m.doc_download_ocr()}</a
						>
					{/if}
					{#if doc.files.length > 1}
						<a href={zipUrl} download>{m.doc_all_files_zip()}</a>
					{/if}
					{#if !doc.deleted_at}
						<button class="secondary small" onclick={() => (emailOpen = true)}>{m.doc_send_email()}</button>
					{/if}
					<span class="muted"
						>{file.original_name} · {formatSize(file.size)}{file.page_count
							? ` · ${m.doc_page_count({ n: file.page_count })}`
							: ''}</span
					>
				</div>
			{/if}
		</section>
		<!-- Sous l'aperçu, pour l'avoir sous la main au moment de payer (issue #116). -->
		{#if qr?.payload}
			<button class="qr-pay" onclick={() => (qrOpen = true)}>{m.doc_show_payment_qr()}</button>
		{/if}
		</div>

		<section class="meta">
			{#if phone.current}<div class="results" bind:this={messages}>{@render results()}</div>{/if}
			{#if doc.processing === 'pending'}
				<div class="card info">{m.doc_processing()}</div>
			{:else if doc.processing === 'failed'}
				<div class="card warn">
					<p>{m.doc_processing_failed()}</p>
					<ul>
						{#each doc.files.filter((f) => f.process_error) as f (f.id)}
							<li><strong>{f.original_name}</strong>{m.doc_after_name({ detail: f.process_error ?? '' })}</li>
						{/each}
					</ul>
					{#if canWrite}<button class="secondary small" onclick={reprocess}>{m.doc_reprocess()}</button>{/if}
				</div>
			{/if}
			{#if !readonly && canSplit && doc.status !== 'confirmed' && doc.split_after.length}
				<div class="card info row">
					<span>{m.doc_split_proposed({ pages: doc.split_after.join(', ') })}</span>
					<button
						class="secondary small"
						disabled={saving}
						onclick={() => openSplit(doc?.split_after ?? [])}>{m.doc_view_split()}</button
					>
				</div>
			{/if}
			{#if doc.ai_pending && doc.processing !== 'pending'}
				<div class="card info">
					{m.doc_ai_pending()}
				</div>
			{/if}
			{#if doc.ai_error && canWrite}
				<div class="card warn">
					<p>
						<strong>{m.doc_ai_failed()}</strong>{m.doc_ai_failed_detail({ error: doc.ai_error })}
					</p>
					{#if doc.status === 'confirmed'}
						<p class="small">
							{m.doc_ai_failed_confirmed()}
						</p>
					{:else if ai?.enabled && !readonly}
						<button
							type="button"
							class="secondary small"
							onclick={aiSuggest}
							disabled={aiBusy || doc.processing === 'pending'}
							>{aiBusy ? m.doc_ai_running() : m.doc_ai_suggest()}</button
						>
					{/if}
				</div>
			{/if}
			{#if !phone.current}{@render state(doc)}{/if}
			<form class="card" bind:this={editor} onsubmit={submit}>
				<label
					>{m.common_title()}
					<input bind:value={form.title} required maxlength="300" disabled={readonly} />
				</label>
				{#if doc.title_proposal && !doc.deleted_at}
					<p class="muted small title-hint">
						{m.doc_title_proposal({ title: doc.title_proposal })}{#if doc.status === 'unconfirmed' && ['file', 'generated'].includes(doc.title_source)}&nbsp;{m.doc_applied_on_confirm()}{/if}
						{#if canWrite}
							<button type="button" class="secondary small" onclick={generateTitle}>{m.doc_apply_title()}</button>
						{/if}
					</p>
				{:else if doc.title_source === 'generated'}
					<p class="muted small title-hint">{m.doc_title_generated()}</p>
				{/if}
				<div class="grid2">
					<label
						>{m.common_category()}
						<select bind:value={form.category_id} disabled={readonly}>
							<option value="">—</option>
							{#each catalog.categories as c (c.id)}<option value={c.id}>{c.name}</option>{/each}
						</select>
						{@render cands('category')}
					</label>
					<label
						>{m.doc_date()}
						<input type="date" bind:value={form.document_date} disabled={readonly} />
						{@render cands('date')}
					</label>
				</div>
				<label
					>{m.common_correspondent()}
					<div class="row nowrap">
						<select bind:value={form.correspondent_id} disabled={readonly}>
							<option value="">—</option>
							{#each catalog.correspondents as c (c.id)}<option value={c.id}>{c.name}</option>{/each}
						</select>
						{#if !readonly}
							<button type="button" class="secondary small" onclick={newCorrespondent}>{m.doc_new()}</button>
						{/if}
					</div>
					{@render cands('correspondent')}
				</label>

				{#if shownFields.length}
					<div class="grid2">
						{#each shownFields as { field, required } (field.id)}
							<label>
								{field.name}{required ? ' *' : ''}
								{#if field.kind === 'select'}
									<select bind:value={form.fields[field.id]} disabled={readonly}>
										<option value={null}>—</option>
										{#each choicesOf(field) as c (c)}<option value={c}>{c}</option>{/each}
									</select>
								{:else if field.kind === 'boolean'}
									<select bind:value={form.fields[field.id]} disabled={readonly}>
										<option value={null}>—</option>
										<option value={true}>{m.common_yes()}</option>
										<option value={false}>{m.common_no()}</option>
									</select>
								{:else if field.kind === 'date'}
									<input type="date" bind:value={form.fields[field.id]} disabled={readonly} />
								{:else if field.kind === 'monetary'}
									<input
										inputmode="decimal"
										placeholder={field.options.currency}
										bind:value={form.fields[field.id]}
										disabled={readonly}
									/>
								{:else if field.kind === 'number'}
									<input inputmode="decimal" bind:value={form.fields[field.id]} disabled={readonly} />
								{:else}
									<input bind:value={form.fields[field.id]} maxlength="1000" disabled={readonly} />
								{/if}
								{@render cands('custom', field.id)}
							</label>
						{/each}
					</div>
				{/if}

				<div class="field-block">
					<span class="label">{m.common_tags()}</span>
					<div class="row tags">
						{#each form.tag_ids as tid (tid)}
							{@const t = catalog.tag(tid)}
							{#if t}
								<span class="tag" style:--tag={t.color}
									>{t.name}
									{#if !readonly}
										<button
											type="button"
											aria-label={m.doc_remove_tag({ name: t.name })}
											onclick={() => (form.tag_ids = form.tag_ids.filter((x) => x !== tid))}>×</button
										>
									{/if}
								</span>
							{/if}
						{/each}
					</div>
					{#if !readonly && proposedTags.length}
						<div class="cands">
							<span class="muted small">{texts.candidates.proposedTags}</span>
							{#each proposedTags as t (t.id)}
								<button
									type="button"
									class="cand"
									title={texts.candidates.addTagHint}
									onclick={() => (form.tag_ids = [...form.tag_ids, t.id])}
									>+ {catalog.tag(t.id)?.name} · {sourcesOf(t.option)} · {percent(t.option.score)}</button
								>
							{/each}
						</div>
					{/if}
					{#if !readonly}
						<div class="suggest">
							<input
								placeholder={m.doc_tag_placeholder()}
								bind:value={tagInput}
								onkeydown={tagKey}
							/>
							{#if tagSuggestions.length}
								<ul>
									{#each tagSuggestions as t (t.id)}
										<li><button type="button" onclick={() => addTag(t)}>{t.name}</button></li>
									{/each}
								</ul>
							{/if}
						</div>
					{/if}
				</div>

				<label
					>{m.doc_notes()}
					<textarea rows="3" bind:value={form.notes} disabled={readonly}></textarea>
				</label>

				{#if !readonly}
					<div class="row">
						{#if mode}
							<button type="button" disabled={saving} onclick={fileAndNext} title={m.doc_shortcut_validate()}
								>{texts.actions.validateNext}</button
							>
							<button class="secondary" disabled={saving}>{texts.actions.save}</button>
						{:else}
							{#if doc.status !== 'confirmed'}
								<button type="button" disabled={saving} onclick={() => save(true)}>{texts.actions.validate}</button>
							{/if}
							<button class={doc.status === 'confirmed' ? '' : 'secondary'} disabled={saving}
								>{texts.actions.save}</button
							>
							{#if doc.status !== 'unconfirmed'}
								<button type="button" class="secondary" disabled={saving} onclick={unconfirm}
									>{texts.actions.returnToFile}</button
								>
							{/if}
						{/if}
					</div>
				{/if}
			</form>

			{#if history.length}
				<details class="card history">
					<summary>{texts.candidates.history(history.length)}</summary>
					<div class="table-wrap">
						<table>
							<thead><tr>{#each texts.candidates.historyHead as h (h)}<th>{h}</th>{/each}</tr></thead>
							<tbody>
								{#each history as c (c.id)}
									<tr>
										<td
											>{c.field === 'custom' && c.field_id
												? (catalog.field(c.field_id)?.name ?? texts.fields.custom)
												: texts.fields[c.field]}</td
										>
										<td>{candidateLabel(c)}</td>
										<td title={c.reason}
											>{texts.sources[c.source] ?? c.source}{c.method ? ` · ${texts.methods[c.method] ?? c.method}` : ''}</td
										>
										<td class="num">{percent(c.confidence)}</td>
										<td>{formatDate(c.created_at)}</td>
										<td>{formatDate(c.stale_at!)}</td>
									</tr>
								{/each}
							</tbody>
						</table>
					</div>
				</details>
			{/if}

			<!-- Pendant le traitement, échéances et relecture ne sont pas encore lisibles :
			     les cartes apparaissent à la fin du traitement (issue #86). -->
			{#if !doc.deleted_at && doc.processing !== 'pending'}
				<DocumentDeadlines documentId={doc.id} {canWrite} version={doc.updated_at} />
			{/if}

			{#if qr}
				<FoldCard title={m.doc_qr_bill()} fold={phone.current} attention={!qr.payload}>
					<dl class="qr">
						<dt>{m.doc_qr_creditor()}</dt>
						<dd>{qr.creditor.name}<br /><span class="muted">{qr.creditor.address.join(', ')}</span></dd>
						<dt>{m.doc_qr_account()}</dt>
						<dd><code>{formatIban(qr.iban)}</code></dd>
						<dt>{m.doc_qr_amount()}</dt>
						<dd>{qr.amount ? `${qr.currency} ${qr.amount}` : m.doc_qr_open_amount()}</dd>
						{#if qr.reference}<dt>{m.doc_qr_reference()}</dt><dd><code>{qr.reference}</code></dd>{/if}
						{#if qr.message}<dt>{m.doc_qr_message()}</dt><dd>{qr.message}</dd>{/if}
						{#if qr.debtor}<dt>{m.doc_qr_payable_by()}</dt><dd>{qr.debtor.name}</dd>{/if}
					</dl>
					{#if qr.payload_rejected}
						<p class="muted small">
							{m.doc_qr_rejected()}
						</p>
					{:else if !qr.payload}
						<p class="muted small">
							{m.doc_qr_reprocess()}
						</p>
					{/if}
				</FoldCard>
			{:else if doc.extracted?.qr_unread && doc.processing !== 'pending'}
				<FoldCard title={m.doc_qr_bill()} fold={phone.current} attention>
					<p class="muted small">
						{m.doc_qr_unread()}
					</p>
				</FoldCard>
			{/if}

			{#if !doc.deleted_at && doc.processing !== 'pending'}
				<RereadPanel documentId={doc.id} fold={phone.current} {canWrite} {ai} version={doc.updated_at} onchanged={load} />
			{/if}

			{#if doc.content}
				<details class="card text">
					<summary
						>{m.doc_extracted_text({ n: doc.content.length, count: formatNumber(doc.content.length) })}</summary
					>
					<pre>{doc.content}</pre>
				</details>
			{/if}

			<FoldCard title={m.doc_files()} fold={phone.current} count={doc.files.length} attention={doc.files.some((f) => f.process_error)}>
				<ul class="plain">
					{#each doc.files as f, i (f.id)}
						<li class="row">
							<span>{i + 1}. {f.original_name}</span>
							<span class="muted">{formatSize(f.size)}</span>
							{#if f.ocr_name}<span class="badge">{f.mime_type === 'text/plain' ? 'PDF' : 'OCR'}</span>{/if}
							{#if f.process_error}<span class="badge err" title={f.process_error}>{m.doc_error_badge()}</span>{/if}
							{#if !readonly && doc.files.length > 1}
								<button class="secondary small" onclick={() => detach(f.id, f.original_name)}>{m.doc_detach()}</button>
								<button class="danger small" onclick={() => removeFile(f.id, f.original_name)}>{m.common_remove()}</button>
							{/if}
						</li>
					{/each}
				</ul>
				{#if !readonly}
					<button class="secondary small" onclick={() => fileInput?.click()}>{m.doc_add_files()}</button>
					<button class="secondary small" onclick={reprocess} disabled={doc.processing === 'pending'}
						>{m.doc_reprocess()}</button
					>
					{#if ai?.enabled && doc.status !== 'confirmed'}
						<button
							class="secondary small"
							onclick={aiSuggest}
							disabled={aiBusy || doc.processing === 'pending'}
							title={m.doc_ai_privacy({ provider: ai.provider })}
							>{aiBusy ? m.doc_ai_running() : m.doc_ai_suggest()}</button
						>
					{/if}
					{#if canSplit}
						<button
							class="secondary small"
							onclick={() => openSplit([])}
							disabled={saving || doc.processing === 'pending'}>{m.doc_split()}</button
						>
					{/if}
					<input bind:this={fileInput} type="file" multiple hidden onchange={(e) => addFiles(e.currentTarget.files)} />
					<div class="suggest merge">
						<input
							placeholder={m.doc_merge_placeholder()}
							bind:value={mergeSearch}
							oninput={searchMerge}
						/>
						{#if mergeResults.length}
							<ul>
								{#each mergeResults as d (d.id)}
									<li><button type="button" onclick={() => mergeWith(d)}>{d.title}</button></li>
								{/each}
							</ul>
						{/if}
					</div>
				{/if}
			</FoldCard>

			<FoldCard title={m.common_folders()} fold={phone.current} count={doc.folders.length}>
				{#if doc.folders.length}
					<ul class="plain">
						{#each doc.folders as f (f.id)}
							{@const content = folderContents[f.id]}
							<li>
								<details class="folder" ontoggle={(e) => toggleFolder(e, f.id)}>
									<summary class="row">
										<span class="folder-title">{f.title}</span>
										<a href="/dossiers/{f.id}" class="small">{m.doc_open_folder()}</a>
										{#if !readonly}
											<button
												class="secondary small"
												onclick={(e) => {
													e.preventDefault();
													act(api.delete(`/folders/${f.id}/documents/${id}`), m.doc_removed_from_folder());
												}}>{m.common_remove()}</button
											>
										{/if}
									</summary>
									{#if content === 'loading' || content === undefined}
										<p class="muted small">{m.common_loading()}</p>
									{:else if content === 'error'}
										<p class="error small">{m.doc_folder_load_failed()}</p>
									{:else if content.length <= 1}
										<p class="muted small">{m.doc_folder_empty()}</p>
									{:else}
										<ol class="folder-docs">
											{#each content as d (d.id)}
												<li class:current={d.id === id}>
													{#if d.id === id}
														<strong>{d.title}</strong> <span class="muted small">{m.doc_this_document()}</span>
													{:else}
														<a href={mode ? queue.queueUrl(mode, d.id) : `/documents/${d.id}`}>{d.title}</a>
													{/if}
													{#if d.document_date}<span class="muted small"> · {formatDay(d.document_date)}</span>{/if}
													{#if d.category_id}<span class="muted small"> · {catalog.category(d.category_id)?.name ?? ''}</span>{/if}
												</li>
											{/each}
										</ol>
									{/if}
								</details>
							</li>
						{/each}
					</ul>
				{:else}
					<p class="muted">{m.doc_no_folder()}</p>
				{/if}
				{#if !readonly && folders.length}
					<div class="row nowrap">
						<select bind:value={folderChoice} aria-label={m.doc_folder()}>
							<option value="">{m.doc_add_to_folder()}</option>
							{#each folders.filter((f) => !doc?.folders.some((x) => x.id === f.id)) as f (f.id)}
								<option value={f.id}>{f.title}</option>
							{/each}
						</select>
						<button class="secondary small" disabled={!folderChoice} onclick={addToFolder}>{m.common_add()}</button>
					</div>
				{/if}
			</FoldCard>

			{#if doc.shipment.length}
				<FoldCard title={m.doc_shipment()} fold={phone.current} count={doc.shipment.length}>
					<p class="muted small">{m.doc_shipment_help()}</p>
					<ul class="plain">
						{#each doc.shipment as s (s.id)}
							<li>
								<a href={mode ? queue.queueUrl(mode, s.id) : `/documents/${s.id}`}>{s.title}</a>
								{#if s.document_date}<span class="muted small"> · {formatDay(s.document_date)}</span>{/if}
							</li>
						{/each}
					</ul>
					{#if !readonly}
						<button
							type="button"
							class="secondary small"
							onclick={() => act(api.delete(`/documents/${id}/shipment`), m.doc_removed_from_shipment())}
							>{m.doc_leave_shipment()}</button
						>
					{/if}
				</FoldCard>
			{/if}

			<FoldCard title={m.doc_linked()} fold={phone.current} count={doc.links.length}>
				{#if doc.links.length}
					<ul class="plain">
						{#each doc.links as l (l.document_id)}
							<li class="row">
								<a href="/documents/{l.document_id}">{l.title}</a>
								{#if l.note}<span class="muted">{l.note}</span>{/if}
								{#if !readonly}
									<button
										class="secondary small"
										onclick={() => act(api.delete(`/documents/${id}/links/${l.document_id}`), m.doc_link_removed())}
										>{m.common_remove()}</button
									>
								{/if}
							</li>
						{/each}
					</ul>
				{:else}
					<p class="muted">{m.doc_no_link()}</p>
				{/if}
				{#if !readonly}
					<div class="suggest">
						<input placeholder={m.doc_link_placeholder()} bind:value={linkSearch} oninput={searchLinks} />
						{#if linkResults.length}
							<ul>
								{#each linkResults as d (d.id)}
									<li><button type="button" onclick={() => addLink(d.id)}>{d.title}</button></li>
								{/each}
							</ul>
						{/if}
					</div>
				{/if}
			</FoldCard>

			<p class="muted small">
				{m.doc_meta({
					created: formatDate(doc.created_at),
					updated: formatDate(doc.updated_at),
					source: doc.source
				})}
				{#each originGroups(doc.external_refs) as [system, ids] (system)}
					· {m.doc_origin({ system: system === 'mayan' ? 'Mayan' /* texte-ok */ : system, ids: ids.join(', ') })}
				{/each}
			</p>
			{#if canWrite && !doc.deleted_at}
				<button class="danger" onclick={trash}>{m.doc_trash()}</button>
			{/if}
		</section>
	</div>
	{/if}
{:else if !error}
	<p class="muted">{m.common_loading()}</p>
{/if}
</div>

{#snippet results()}
	{#if error}<p class="error">{error}</p>{/if}
	{#if notice}<p class="success">{notice}</p>{/if}
{/snippet}

{#snippet state(d: DocumentDetail)}
	<div class="state row">
		<span class="badge state-{d.status}">{statusLabels[d.status]}</span>
		{#if d.ai_pending}<span class="badge" title={texts.aiPendingHelp}>{texts.aiPending}</span>{/if}
		{#if (d.status === 'unconfirmed' || d.status === 'sample') && blocking.length && !d.deleted_at}
			<span class="muted small">{texts.candidates.blocking} {blocking.join(', ')}</span>
		{/if}
	</div>
{/snippet}

{#snippet cands(field: Candidate['field'], fid?: string)}
	{@const v = viewOf(field, fid)}
	{#if v && v.options.length && !(v.human && v.options.length === 1)}
		<span class="cands">
			{#each v.options as o, i (i)}
				{@const text = `${optionLabel(field, fid, o)} · ${sourcesOf(o)} · ${percent(o.score)}`}
				{#if isCurrent(field, fid, o)}
					<span class="cand current" title={texts.candidates.retainedHint}>{text}</span>
				{:else if readonly}
					<span class="cand">{text}</span>
				{:else}
					<button
						type="button"
						class="cand"
						title={o.new_correspondent ? texts.candidates.createAndChoose : texts.candidates.chooseHint}
						onclick={() => choose(field, fid, o)}>{text}</button
					>
				{/if}
			{/each}
		</span>
	{/if}
{/snippet}

{#if qrOpen && doc && qr?.payload}
	<QrPayDialog documentId={doc.id} bill={qr} onclose={() => (qrOpen = false)} />
{/if}
{#if emailOpen && doc}
	<EmailDialog documentIds={[doc.id]} subject={doc.title} count={1} onclose={() => (emailOpen = false)} />
{/if}

<style>
	.queue-bar {
		align-items: center;
		position: sticky;
		top: 0.5rem;
		z-index: 2;
	}
	.queue-bar .spacer {
		flex: 1;
	}
	.folder summary {
		cursor: pointer;
		align-items: center;
	}
	.title-hint {
		margin: -0.5rem 0 0.75rem;
	}
	.folder-title {
		font-weight: 600;
	}
	.folder-docs {
		margin: 0.4rem 0 0.6rem 1.2rem;
		padding-left: 1rem;
	}
	.folder-docs li {
		margin: 0.15rem 0;
	}
	.merge {
		margin-top: 0.75rem;
	}
	.layout {
		display: grid;
		grid-template-columns: minmax(0, 3fr) minmax(20rem, 2fr);
		gap: 1rem;
		align-items: start;
	}
	.preview {
		position: sticky;
		top: 1rem;
	}
	/* Single column: nothing stays fixed, the preview would cover the form below it (#363). */
	@media (max-width: 900px) {
		.layout {
			grid-template-columns: minmax(0, 1fr);
		}
		.preview,
		.queue-bar {
			position: static;
		}
	}
	/* Phone (#365): the file is an image that opens it; what follows is easy to tap. */
	h1 {
		margin-bottom: 0.5rem;
		overflow-wrap: anywhere;
	}
	.phone :global(.card) {
		padding: 1rem;
	}
	.phone .preview .open-file,
	.phone .preview .open-file img {
		display: block;
		width: auto;
		max-width: 100%;
		margin: 0 auto;
	}
	.phone .preview .open-file {
		text-align: center;
	}
	.phone .preview img {
		height: auto;
		max-height: 38vh;
	}
	.phone .open-file span {
		display: block;
		padding: 0.6rem;
		font-weight: 500;
	}
	.phone .file-actions {
		gap: 0 1.25rem;
		margin-top: 0;
	}
	.phone .file-actions a,
	.phone .plain a,
	.phone .folder-docs a,
	.phone .queue-bar a {
		display: inline-block;
		padding: 0.6rem 0;
	}
	.phone .qr-pay {
		margin-bottom: 1rem;
	}
	.phone :global(button) {
		min-height: 2.75rem;
	}
	.phone :global(summary) {
		padding: 0.6rem 0;
	}
	.phone :global(details.card) {
		padding-block: 0.4rem;
	}
	.phone :global(details.card[open]) {
		padding-bottom: 1rem;
	}
	.phone :global(details.card > summary) {
		font-size: 1.15rem;
		font-weight: bold;
	}
	.phone :global(details.card > summary h2) {
		font-size: inherit;
	}
	.phone :global(.content > button) {
		margin: 0 0.4rem 0.6rem 0;
	}
	.phone :global(.row),
	.phone .cands {
		gap: 0.6rem;
	}
	.phone .file-actions.row {
		gap: 0 1.25rem;
	}
	.phone span.cand {
		padding-block: 0.6rem;
	}
	.phone .tag button {
		min-width: 2.75rem;
		font-size: 1.1rem;
	}
	.qr-pay {
		width: 100%;
	}
	.preview iframe,
	.preview img {
		width: 100%;
		height: 75vh;
		border: 1px solid var(--border);
		border-radius: 6px;
		background: #fff;
		object-fit: contain;
	}
	.preview img.reduced {
		height: auto;
		max-height: 75vh;
	}
	.file-actions {
		margin-top: 0.5rem;
	}
	.warn {
		border-color: var(--danger);
	}
	.warn ul {
		margin: 0.25rem 0 0.75rem;
		padding-left: 1.2rem;
	}
	.warn p {
		margin: 0;
	}
	.info {
		border-color: var(--accent);
	}
	.cands {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 0.3rem;
		margin-top: 0.3rem;
		font-weight: normal;
	}
	.cand {
		padding: 0.05rem 0.45rem;
		border: 1px solid var(--border);
		border-radius: 4px;
		background: transparent;
		color: inherit;
		font-size: 0.78rem;
		font-weight: normal;
	}
	button.cand {
		cursor: pointer;
		color: var(--accent);
	}
	button.cand:hover {
		background: color-mix(in srgb, var(--accent) 12%, transparent);
	}
	.cand.current {
		border-color: var(--accent);
		background: color-mix(in srgb, var(--accent) 15%, transparent);
	}
	.state {
		margin-bottom: 0.5rem;
		gap: 0.4rem;
	}
	.state-sample {
		border-color: var(--warning, #c80);
	}
	.state-confirmed {
		border-color: var(--success, #2a7);
	}
	.history summary {
		cursor: pointer;
	}
	.num {
		text-align: right;
	}
	.badge.err {
		border-color: var(--danger);
		color: var(--danger);
	}
	.qr {
		display: grid;
		grid-template-columns: auto minmax(0, 1fr);
		gap: 0.25rem 0.75rem;
		margin: 0;
	}
	.qr dt {
		color: var(--muted);
	}
	.qr dd {
		margin: 0;
		overflow-wrap: anywhere;
	}
	.text summary {
		cursor: pointer;
		font-weight: 500;
	}
	.text pre {
		white-space: pre-wrap;
		max-height: 24rem;
		overflow: auto;
		font-size: 0.8rem;
		margin: 0.75rem 0 0;
	}
	.nowrap {
		flex-wrap: nowrap;
	}
	.nowrap select {
		margin: 0;
	}
	.field-block {
		margin-bottom: 0.75rem;
	}
	.label {
		font-weight: 500;
		display: block;
	}
	.tags {
		gap: 0.3rem;
		margin: 0.25rem 0;
	}
	.suggest {
		position: relative;
	}
	.suggest ul {
		position: absolute;
		z-index: 2;
		left: 0;
		right: 0;
		margin: 0;
		padding: 0.25rem 0;
		list-style: none;
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: 6px;
	}
	.suggest li button {
		width: 100%;
		text-align: left;
		background: none;
		border: none;
		color: var(--text);
		border-radius: 0;
	}
	.suggest li button:hover {
		background: var(--bg);
	}
	.plain {
		list-style: none;
		padding: 0;
		margin: 0 0 0.75rem;
	}
	.plain li {
		padding: 0.25rem 0;
	}
	.small {
		font-size: 0.85rem;
	}
</style>
