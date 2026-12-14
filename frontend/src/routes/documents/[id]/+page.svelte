<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import {
		api,
		ask,
		askText,
		catalog,
		errorMessage,
		formatDate,
		formatDay,
		formatIban,
		formatSize,
		query,
		queue,
		session,
		SplitTool,
		statusLabels,
		type AiStatus,
		type DocumentDetail,
		type DocumentPage,
		type Field,
		type Folder,
		type FolderDetail,
		type ReviewNote,
		type SplitResult,
		type Status,
		type Tag,
		type UploadResult,
		EmailDialog,
		DocumentDeadlines,
		RereadPanel
	} from '#lib';

	let id = $derived(page.params.id as string);
	let canWrite = $derived(session.user?.role !== 'reader');
	let isAdmin = $derived(session.user?.role === 'admin');

	// Mode « classement enchaîné » (?file=inbox) ou « revue » (?file=review).
	let mode = $derived.by(() => {
		const m = page.url.searchParams.get('file');
		return queue.isQueueMode(m) ? m : null;
	});
	let remaining = $state<number | null>(null);
	$effect(() => {
		const m = mode;
		void id;
		remaining = null;
		if (m) queue.next(m).then((r) => (remaining = r.remaining)).catch(() => {});
	});

	async function goNext(skipCurrent: boolean) {
		if (!mode) return;
		if (skipCurrent) queue.skip(mode, id);
		const r = await queue.next(mode, id);
		if (r.id) goto(queue.queueUrl(mode, r.id));
		else goto(`/documents${query({ status: mode, done: mode })}`);
	}

	async function fileAndNext() {
		if (await save('filed')) await goNext(false);
	}

	function queueKey(e: KeyboardEvent) {
		if (mode && !readonly && (e.ctrlKey || e.metaKey) && e.key === 'Enter') {
			e.preventDefault();
			fileAndNext();
		}
	}

	let doc = $state<DocumentDetail | null>(null);
	let emailOpen = $state(false);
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
		status: 'inbox' as Status,
		tag_ids: [] as string[],
		fields: {} as Record<string, unknown>
	});

	function fill(d: DocumentDetail) {
		doc = d;
		form = {
			title: d.title,
			category_id: d.category_id ?? '',
			correspondent_id: d.correspondent_id ?? '',
			document_date: d.document_date ?? '',
			notes: d.notes,
			status: d.status,
			tag_ids: [...d.tag_ids],
			fields: Object.fromEntries(d.fields.map((f) => [f.field_id, f.value]))
		};
		if (!d.files.some((f) => f.id === selectedFile)) selectedFile = d.files[0]?.id ?? null;
		applySuggestions();
		baseline = JSON.stringify(form);
	}

	// --- Suggestions (pré-remplissage des champs vides, jamais enregistré sans validation) ---
	let suggested = $state<Record<string, string>>({});
	let baseline = '';
	let dirty = $derived(doc !== null && JSON.stringify(form) !== baseline);

	function applySuggestions() {
		suggested = {};
		const d = doc;
		if (!d || !canWrite || d.deleted_at || d.status === 'filed') return;
		const s = d.suggestions ?? {};
		const why = (k: string) => s.reasons?.[k] ?? 'suggestion';
		if (!form.category_id && s.category_id && catalog.category(s.category_id)) {
			form.category_id = s.category_id;
			suggested.category_id = why('category_id');
		}
		if (!form.correspondent_id && s.correspondent_id && catalog.correspondent(s.correspondent_id)) {
			form.correspondent_id = s.correspondent_id;
			suggested.correspondent_id = why('correspondent_id');
		}
		if (!form.document_date && s.document_date) {
			form.document_date = s.document_date;
			suggested.document_date = why('document_date');
		}
		const newTags = (s.tag_ids ?? []).filter((t) => catalog.tag(t) && !form.tag_ids.includes(t));
		if (newTags.length) {
			form.tag_ids = [...form.tag_ids, ...newTags];
			suggested.tag_ids = why('tag_ids');
		}
		// Montant de la QR-facture : premier champ « montant » vide de la catégorie.
		if (s.amount) {
			const cat = catalog.category(form.category_id || null);
			const target = cat?.fields
				.map((cf) => catalog.field(cf.field_id))
				.find((f) => f?.kind === 'monetary' && (form.fields[f.id] ?? '') === '');
			if (target) {
				form.fields[target.id] = s.amount;
				suggested[`field:${target.id}`] = why('amount');
			}
		}
		// Champs proposés par l'IA : seulement ceux de la catégorie retenue.
		const catFields = catalog.category(form.category_id || null)?.fields.map((cf) => cf.field_id) ?? [];
		for (const [fid, v] of Object.entries(s.fields ?? {})) {
			if (catFields.includes(fid) && (form.fields[fid] ?? '') === '' && v !== null) {
				form.fields[fid] = v;
				suggested[`field:${fid}`] = why(`field:${fid}`);
			}
		}
	}

	/** Valeur suggérée d'un champ (IA, sinon montant de la QR-facture). */
	function suggestedField(fid: string): unknown {
		return doc?.suggestions.fields?.[fid] ?? doc?.suggestions.amount;
	}

	async function load() {
		try {
			const [d] = await Promise.all([api.get<DocumentDetail>(`/documents/${id}`), catalog.load()]);
			fill(d);
			error = '';
		} catch (e) {
			error = errorMessage(e);
		}
	}

	// Pendant le traitement, la fiche se met à jour ; les saisies en cours ne sont pas écrasées.
	$effect(() => {
		if (doc?.processing !== 'pending') return;
		const t = setTimeout(async () => {
			try {
				const d = await api.get<DocumentDetail>(`/documents/${id}`);
				if (d.processing === 'pending') {
					if (dirty) doc = d;
					else fill(d);
				} else if (dirty) {
					doc = d;
					notice = 'Traitement terminé : de nouvelles suggestions sont disponibles.';
				} else {
					fill(d);
					if (Object.keys(suggested).length) notice = 'Traitement terminé : champs pré-remplis.';
				}
			} catch {
				/* nouvel essai au prochain passage */
			}
		}, 3000);
		return () => clearTimeout(t);
	});

	async function reprocess() {
		await act(api.post(`/documents/${id}/reprocess`), 'Traitement relancé.');
	}

	$effect(() => {
		catalog.load().catch((e) => (error = errorMessage(e)));
	});
	$effect(() => {
		void id;
		doc = null;
		notice = '';
		load();
	});

	let file = $derived(doc?.files.find((f) => f.id === selectedFile) ?? null);
	let fileUrl = $derived(file ? `/api/v1/documents/${id}/files/${file.id}/content` : '');
	// Aperçu : la version OCR (texte sélectionnable, TIFF multipage, HEIC) si elle
	// existe ; à défaut, la miniature pour les formats que le navigateur n'affiche pas.
	let preview = $derived.by(() => {
		if (!file) return null;
		const m = file.mime_type;
		if (['image/jpeg', 'image/png', 'image/webp', 'image/gif'].includes(m)) return { kind: 'img', url: fileUrl };
		if (file.ocr_name) return { kind: 'frame', url: `${fileUrl}?version=ocr` };
		if (m === 'application/pdf' || m === 'text/plain') return { kind: 'frame', url: fileUrl };
		if (file.has_thumbnail) return { kind: 'thumb', url: `/api/v1/documents/${id}/files/${file.id}/thumbnail` };
		return null;
	});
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

	async function save(status?: Status): Promise<boolean> {
		saving = true;
		error = '';
		notice = '';
		try {
			const fields: Record<string, unknown> = {};
			for (const { field } of shownFields) {
				const v = form.fields[field.id];
				fields[field.id] = v === '' || v === undefined ? null : v;
			}
			fill(
				await api.patch<DocumentDetail>(`/documents/${id}`, {
					title: form.title,
					category_id: form.category_id || null,
					correspondent_id: form.correspondent_id || null,
					document_date: form.document_date || null,
					notes: form.notes,
					status: status ?? form.status,
					tag_ids: form.tag_ids,
					fields
				})
			);
			notice = 'Modifications enregistrées.';
			catalog.load(true);
			return true;
		} catch (e) {
			error = errorMessage(e);
			return false;
		} finally {
			saving = false;
		}
	}

	function submit(e: SubmitEvent) {
		e.preventDefault();
		save();
	}

	// --- Revue des écarts (F-26) ---
	const applicable = ['title', 'category_id', 'correspondent_id', 'document_date', 'tag_ids'];
	const reviewLabels: Record<string, string> = {
		title: 'Titre',
		category_id: 'Catégorie',
		correspondent_id: 'Correspondant',
		document_date: 'Date',
		tag_ids: 'Étiquettes',
		migration: 'Migration'
	};
	function originGroups(refs: { system: string; external_id: string }[] | undefined): [string, string[]][] {
		const m = new Map<string, string[]>();
		for (const r of refs ?? []) m.set(r.system, [...(m.get(r.system) ?? []), r.external_id]);
		return [...m];
	}
	function reviewValue(field: string, v: unknown): string {
		if (v === null || v === undefined || v === '') return '—';
		if (field === 'category_id') return catalog.category(String(v))?.name ?? String(v);
		if (field === 'correspondent_id') return catalog.correspondent(String(v))?.name ?? String(v);
		if (field === 'document_date') return formatDay(String(v));
		if (field === 'tag_ids' && Array.isArray(v))
			return v.map((t) => catalog.tag(String(t))?.name ?? String(t)).join(', ') || '—';
		return typeof v === 'string' ? v : JSON.stringify(v);
	}
	function isApplied(n: ReviewNote): boolean {
		if (!applicable.includes(n.field)) return false;
		const cur = (form as Record<string, unknown>)[n.field];
		if (n.field === 'tag_ids')
			return Array.isArray(n.proposed) && n.proposed.every((t) => form.tag_ids.includes(String(t)));
		return (cur ?? '') === (n.proposed ?? '');
	}
	function applyNote(n: ReviewNote) {
		const v = n.proposed;
		if (n.field === 'title' && typeof v === 'string') form.title = v;
		else if (n.field === 'category_id') form.category_id = v ? String(v) : '';
		else if (n.field === 'correspondent_id') form.correspondent_id = v ? String(v) : '';
		else if (n.field === 'document_date') form.document_date = v ? String(v) : '';
		else if (n.field === 'tag_ids' && Array.isArray(v))
			form.tag_ids = [...new Set([...form.tag_ids, ...v.map(String)])];
	}

	// --- Écart avec la proposition de la reprise par l'IA (F-62) ---
	interface Gap {
		key: string;
		label: string;
		field: string;
		current: unknown;
		proposed: unknown;
		apply: () => void;
		applied: () => boolean;
	}
	let gaps = $derived.by((): Gap[] => {
		const d = doc;
		const p = d?.ai_proposal;
		if (!d || !p || !d.ai_gap) return [];
		const out: Gap[] = [];
		if (p.category_id && p.category_id !== d.category_id)
			out.push({
				key: 'category_id',
				label: 'Catégorie',
				field: 'category_id',
				current: d.category_id,
				proposed: p.category_id,
				apply: () => (form.category_id = p.category_id!),
				applied: () => form.category_id === p.category_id
			});
		if (p.correspondent_id && p.correspondent_id !== d.correspondent_id)
			out.push({
				key: 'correspondent_id',
				label: 'Correspondant',
				field: 'correspondent_id',
				current: d.correspondent_id,
				proposed: p.correspondent_id,
				apply: () => (form.correspondent_id = p.correspondent_id!),
				applied: () => form.correspondent_id === p.correspondent_id
			});
		if (p.document_date && p.document_date !== d.document_date)
			out.push({
				key: 'document_date',
				label: 'Date',
				field: 'document_date',
				current: d.document_date,
				proposed: p.document_date,
				apply: () => (form.document_date = p.document_date!),
				applied: () => form.document_date === p.document_date
			});
		const missing = (p.tag_ids ?? []).filter((t) => !d.tag_ids.includes(t) && catalog.tag(t));
		if (missing.length)
			out.push({
				key: 'tag_ids',
				label: 'Étiquettes',
				field: 'tag_ids',
				current: d.tag_ids,
				proposed: missing,
				apply: () => (form.tag_ids = [...new Set([...form.tag_ids, ...missing])]),
				applied: () => missing.every((t) => form.tag_ids.includes(t))
			});
		const saved = Object.fromEntries(d.fields.map((f) => [f.field_id, f.value]));
		for (const [fid, v] of Object.entries(p.fields ?? {})) {
			if (JSON.stringify(saved[fid]) === JSON.stringify(v)) continue;
			out.push({
				key: `field:${fid}`,
				label: catalog.field(fid)?.name ?? 'Champ',
				field: 'field',
				current: saved[fid],
				proposed: v,
				apply: () => (form.fields = { ...form.fields, [fid]: v }),
				applied: () => JSON.stringify(form.fields[fid]) === JSON.stringify(v)
			});
		}
		return out;
	});
	async function gapReviewed() {
		// Modifications en cours (propositions appliquées, champs pré-remplis non encore
		// enregistrés) : enregistrées d'abord, jamais perdues.
		const pending = dirty || Object.keys(suggested).length > 0;
		if (pending && !(await save())) return;
		await act(
			api.delete(`/documents/${id}/ai-gap`),
			pending ? 'Modifications enregistrées, écart examiné.' : 'Écart examiné.'
		);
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
			if (dirty) {
				doc = d;
				notice = 'Proposition de l’IA reçue : enregistrez ou annulez vos modifications pour la voir.';
			} else {
				fill(d);
				notice = `Proposition de l’IA reçue (coût estimé ${(r.cost_micros / 1e6).toFixed(4)} $) : vérifiez les champs marqués avant d’enregistrer.`;
			}
		} catch (e) {
			error = errorMessage(e);
			load();
		} finally {
			aiBusy = false;
		}
	}
	async function createSuggestedCorrespondent() {
		const n = doc?.suggestions.new_correspondent;
		if (!n) return;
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
	function splitDone(r: SplitResult) {
		splitting = false;
		if (r.documents[0]) goto(mode ? queue.queueUrl(mode, r.documents[0]) : `/documents/${r.documents[0]}`);
	}

	async function detach(fid: string, name: string) {
		const ok = await ask({
			title: 'Détacher le fichier ?',
			message: `« ${name} » deviendra un document à part, à classer séparément.`,
			confirmLabel: 'Détacher'
		});
		if (!ok) return;
		error = '';
		try {
			const d = await api.post<DocumentDetail>(`/documents/${id}/files/${fid}/detach`);
			await load();
			notice = `Fichier détaché : nouveau document « ${d.title} ».`;
		} catch (e) {
			error = errorMessage(e);
		}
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
			title: 'Fusionner les documents ?',
			message: `Les fichiers, étiquettes, dossiers et notes de « ${other.title} » seront réunis dans ce document, puis « ${other.title} » sera supprimé. Sa catégorie et ses champs ne sont pas repris.`,
			confirmLabel: 'Fusionner',
			danger: true
		});
		if (!ok) return;
		mergeSearch = '';
		mergeResults = [];
		await act(api.post(`/documents/${id}/merge`, { source_ids: [other.id] }), `« ${other.title} » a été fusionné dans ce document.`);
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
			if (tagSuggestions.length === 1) addTag(tagSuggestions[0]);
			else createTag();
		}
	}

	// --- Correspondant créé à la volée ---
	async function newCorrespondent() {
		const name = await askText({
			title: 'Nouveau correspondant',
			input: { label: 'Nom', maxlength: 200, placeholder: 'ex. Banque Cantonale' },
			confirmLabel: 'Créer'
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
			if (r.documents[0]) fill(r.documents[0]);
			const problems = [
				...r.duplicates.map((d) => `${d.name} : déjà présent dans « ${d.title} »`),
				...r.rejected.map((x) => `${x.name} : ${x.reason}`)
			];
			error = problems.join(' · ');
		} catch (e) {
			error = errorMessage(e);
		} finally {
			if (fileInput) fileInput.value = '';
		}
	}

	async function removeFile(fid: string, name: string) {
		const ok = await ask({
			title: 'Retirer le fichier ?',
			message: `« ${name} » sera retiré de ce document et supprimé du disque.`,
			confirmLabel: 'Retirer',
			danger: true
		});
		if (!ok) return;
		await act(api.delete(`/documents/${id}/files/${fid}`), 'Fichier retiré.');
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
	}

	// --- Corbeille ---
	async function trash() {
		const ok = await ask({
			title: 'Mettre à la corbeille ?',
			message: `Le document pourra être restauré pendant la durée de conservation de la corbeille.`,
			confirmLabel: 'Mettre à la corbeille',
			danger: true
		});
		if (!ok) return;
		await act(api.delete(`/documents/${id}`), 'Document mis à la corbeille.');
	}
	async function purge() {
		const ok = await ask({
			title: 'Supprimer définitivement ?',
			message: 'Le document et ses fichiers seront effacés. Cette action est irréversible.',
			confirmLabel: 'Supprimer définitivement',
			danger: true
		});
		if (!ok) return;
		try {
			await api.delete(`/documents/${id}/purge`);
			goto('/documents?trash=true');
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
	$effect(() => {
		void id;
		folderContents = {};
	});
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
			'Document ajouté au dossier.'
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
		await act(api.post(`/documents/${id}/links`, { document_id: other }), 'Lien ajouté.');
	}
</script>

<svelte:head>
	<title>{doc?.title ?? 'Document'} · Gedeon</title>
</svelte:head>

<svelte:window onkeydown={queueKey} />

{#if mode}
	<div class="card queue-bar row">
		<strong>{mode === 'inbox' ? 'Classement' : 'Revue'}</strong>
		<span class="muted"
			>{remaining === null ? '' : `${remaining} document${remaining > 1 ? 's' : ''} ${mode === 'inbox' ? 'à classer' : 'à vérifier'}`}</span
		>
		<span class="spacer"></span>
		<button class="secondary small" onclick={() => goNext(true)}>Passer</button>
		<a href="/documents?status={mode}">Quitter</a>
	</div>
{:else}
	<p><a href="/documents">← Documents</a></p>
{/if}

{#if error}<p class="error">{error}</p>{/if}
{#if notice}<p class="success">{notice}</p>{/if}

{#if doc}
	{#if doc.deleted_at}
		<div class="card warn row">
			<span>Ce document est dans la corbeille depuis le {formatDate(doc.deleted_at)}.</span>
			{#if canWrite}
				<button class="small" onclick={() => act(api.post(`/documents/${id}/restore`), 'Document restauré.')}
					>Restaurer</button
				>
			{/if}
			{#if isAdmin}
				<button class="danger small" onclick={purge}>Supprimer définitivement</button>
			{/if}
		</div>
	{/if}

	{#if splitting && doc.files[0]}
		<SplitTool
			documentId={id}
			fileId={doc.files[0].id}
			pages={doc.files[0].page_count ?? 0}
			title={doc.title}
			initialCuts={splitCuts}
			ondone={splitDone}
			oncancel={() => (splitting = false)}
		/>
	{:else}
	<div class="layout">
		<section class="preview card">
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
				{#if preview?.kind === 'frame'}
					<iframe src={preview.url} title={file.original_name}></iframe>
				{:else if preview?.kind === 'img'}
					<a href={preview.url} target="_blank" rel="noopener" title="Ouvrir en taille réelle"
						><img src={preview.url} alt={file.original_name} /></a
					>
				{:else if preview?.kind === 'thumb'}
					<img class="reduced" src={preview.url} alt={file.original_name} />
					<p class="muted small">Aperçu réduit : ce format ne s’affiche pas dans le navigateur. Téléchargez l’original pour le voir en entier.</p>
				{:else if doc.processing === 'pending'}
					<p class="muted">Aperçu en préparation…</p>
				{:else}
					<p class="muted">Aperçu indisponible pour ce type de fichier.</p>
				{/if}
				<div class="row file-actions">
					{#if preview && preview.kind !== 'thumb'}
						<a href={preview.url} target="_blank" rel="noopener">Ouvrir dans un onglet</a>
					{/if}
					<a href="{fileUrl}?download=true">Télécharger l’original</a>
					{#if file.ocr_name}
						<a href="{fileUrl}?version=ocr&download=true">Télécharger la version OCR (PDF)</a>
					{/if}
					{#if doc.files.length > 1}
						<a href={zipUrl} download>Tous les fichiers (ZIP)</a>
					{/if}
					{#if !doc.deleted_at}
						<button class="secondary small" onclick={() => (emailOpen = true)}>Envoyer par e-mail…</button>
					{/if}
					<span class="muted"
						>{file.original_name} · {formatSize(file.size)}{file.page_count
							? ` · ${file.page_count} page${file.page_count > 1 ? 's' : ''}`
							: ''}</span
					>
				</div>
			{/if}
		</section>

		<section class="meta">
			{#if doc.processing === 'pending'}
				<div class="card info">Traitement en cours (texte, OCR, suggestions)… La fiche se met à jour d’elle-même.</div>
			{:else if doc.processing === 'failed'}
				<div class="card warn">
					<p>Le traitement a échoué :</p>
					<ul>
						{#each doc.files.filter((f) => f.process_error) as f (f.id)}
							<li><strong>{f.original_name}</strong> : {f.process_error}</li>
						{/each}
					</ul>
					{#if canWrite}<button class="secondary small" onclick={reprocess}>Relancer le traitement</button>{/if}
				</div>
			{/if}
			{#if !readonly && canSplit && doc.status !== 'filed' && doc.suggestions.split_after?.length}
				<div class="card info row">
					<span
						>Ce fichier semble réunir plusieurs documents : découpage proposé après la page
						{doc.suggestions.split_after.join(', ')} ({doc.suggestions.reasons?.split_after ?? 'suggestion'}).</span
					>
					<button
						class="secondary small"
						onclick={() => {
							splitCuts = doc?.suggestions.split_after ?? [];
							splitting = true;
						}}>Voir le découpage…</button
					>
				</div>
			{/if}
			{#if doc.ai_error && canWrite}
				<div class="card warn">
					<p>
						<strong>Proposition de l’IA impossible</strong> : {doc.ai_error}. À classer à la main.
					</p>
					{#if doc.status === 'filed'}
						<p class="small">
							Vérifiez le classement puis enregistrez : l’échec est alors considéré comme traité. Pour redemander une
							proposition, passez d’abord le document à l’état « À vérifier ».
						</p>
					{:else if ai?.enabled && !readonly}
						<button
							type="button"
							class="secondary small"
							onclick={aiSuggest}
							disabled={aiBusy || doc.processing === 'pending'}
							>{aiBusy ? 'Proposition en cours…' : 'Proposer un classement par l’IA'}</button
						>
					{/if}
				</div>
			{/if}
			{#if Object.keys(suggested).length}
				<p class="sugg-note">
					<span class="sugg">suggéré</span> Champs pré-remplis automatiquement : vérifiez-les avant d’enregistrer.
				</p>
			{/if}
			{#if doc.ai_gap && doc.ai_proposal}
				<div class="card warn review">
					<h2>Écart avec la proposition de l’IA</h2>
					{#if gaps.length}
						<table>
							<thead><tr><th>Champ</th><th>Actuel</th><th>Proposé par l’IA</th><th></th></tr></thead>
							<tbody>
								{#each gaps as g (g.key)}
									<tr>
										<td>{g.label}</td>
										<td>{reviewValue(g.field, g.current)}</td>
										<td>{reviewValue(g.field, g.proposed)}</td>
										<td>
											{#if !readonly}
												{#if g.applied()}<span class="muted small">appliqué</span>{:else}<button
														type="button"
														class="secondary small"
														onclick={g.apply}>Appliquer</button
													>{/if}
											{/if}
										</td>
									</tr>
								{/each}
							</tbody>
						</table>
					{/if}
					{#if doc.ai_proposal.new_correspondent && !doc.correspondent_id}
						<p class="small">Correspondant proposé, absent de la liste : « {doc.ai_proposal.new_correspondent.name} ».</p>
					{/if}
					<p class="muted small">
						Proposition faite lors de la reprise du fonds migré ; rien n’a été modifié. Appliquez ce qui convient puis
						classez le document : l’écart est alors considéré comme examiné. « Marquer comme examiné » enregistre aussi
						les modifications en cours.
					</p>
					{#if !readonly}
						<button type="button" class="secondary small" onclick={gapReviewed}>Marquer comme examiné</button>
					{/if}
				</div>
			{/if}
			{#if doc.review_notes?.length}
				<div class="card warn review">
					<h2>Écarts à vérifier</h2>
					<table>
						<thead><tr><th>Champ</th><th>Actuel</th><th>Proposé</th><th></th></tr></thead>
						<tbody>
							{#each doc.review_notes as n, i (i)}
								<tr>
									<td>{reviewLabels[n.field] ?? n.field}</td>
									<td>{reviewValue(n.field, n.current)}</td>
									<td>
										{reviewValue(n.field, n.proposed)}
										{#if n.message}<br /><span class="muted small">{n.message}</span>{/if}
									</td>
									<td>
										{#if !readonly && applicable.includes(n.field)}
											{#if isApplied(n)}
												<span class="muted small">appliqué</span>
											{:else}
												<button type="button" class="secondary small" onclick={() => applyNote(n)}>Appliquer</button>
											{/if}
										{/if}
									</td>
								</tr>
							{/each}
						</tbody>
					</table>
					<p class="muted small">
						Appliquez les propositions retenues, corrigez au besoin, puis validez : le document passe à « classé » et
						les écarts disparaissent.
					</p>
				</div>
			{/if}
			<form class="card" onsubmit={submit}>
				<label
					>Titre
					<input bind:value={form.title} required maxlength="300" disabled={readonly} />
				</label>
				<div class="grid2">
					<label
						>Catégorie {@render badge('category_id', form.category_id === doc.suggestions.category_id)}
						<select bind:value={form.category_id} disabled={readonly}>
							<option value="">—</option>
							{#each catalog.categories as c (c.id)}<option value={c.id}>{c.name}</option>{/each}
						</select>
					</label>
					<label
						>Date du document {@render badge('document_date', form.document_date === doc.suggestions.document_date)}
						<input type="date" bind:value={form.document_date} disabled={readonly} />
					</label>
				</div>
				<label
					>Correspondant {@render badge('correspondent_id', form.correspondent_id === doc.suggestions.correspondent_id)}
					<div class="row nowrap">
						<select bind:value={form.correspondent_id} disabled={readonly}>
							<option value="">—</option>
							{#each catalog.correspondents as c (c.id)}<option value={c.id}>{c.name}</option>{/each}
						</select>
						{#if !readonly}
							<button type="button" class="secondary small" onclick={newCorrespondent}>Nouveau</button>
						{/if}
					</div>
					{#if !readonly && !form.correspondent_id && doc.suggestions.new_correspondent}
						<span class="new-corr">
							<span class="sugg">suggéré · {doc.suggestions.reasons?.new_correspondent ?? 'suggestion'}</span>
							« {doc.suggestions.new_correspondent.name} », absent de la liste
							{#if doc.suggestions.new_correspondent.aliases.length}(alias : {doc.suggestions.new_correspondent.aliases.join(
									', '
								)}){/if}
							<button type="button" class="secondary small" onclick={createSuggestedCorrespondent}>Créer et choisir</button>
						</span>
					{/if}
				</label>

				{#if shownFields.length}
					<div class="grid2">
						{#each shownFields as { field, required } (field.id)}
							<label>
								{field.name}{required ? ' *' : ''}
								{@render badge(`field:${field.id}`, form.fields[field.id] === suggestedField(field.id))}
								{#if field.kind === 'select'}
									<select bind:value={form.fields[field.id]} disabled={readonly}>
										<option value={null}>—</option>
										{#each field.options.choices ?? [] as c (c)}<option value={c}>{c}</option>{/each}
									</select>
								{:else if field.kind === 'boolean'}
									<select bind:value={form.fields[field.id]} disabled={readonly}>
										<option value={null}>—</option>
										<option value={true}>Oui</option>
										<option value={false}>Non</option>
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
							</label>
						{/each}
					</div>
				{/if}

				<div class="field-block">
					<span class="label">Étiquettes {@render badge('tag_ids', true)}</span>
					<div class="row tags">
						{#each form.tag_ids as tid (tid)}
							{@const t = catalog.tag(tid)}
							{#if t}
								<span class="tag" style:--tag={t.color}
									>{t.name}
									{#if !readonly}
										<button
											type="button"
											aria-label="Retirer {t.name}"
											onclick={() => (form.tag_ids = form.tag_ids.filter((x) => x !== tid))}>×</button
										>
									{/if}
								</span>
							{/if}
						{/each}
					</div>
					{#if !readonly}
						<div class="suggest">
							<input
								placeholder="Ajouter une étiquette (Entrée pour créer)"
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
					>Notes
					<textarea rows="3" bind:value={form.notes} disabled={readonly}></textarea>
				</label>

				{#if !readonly}
					<div class="row">
						<label class="inline"
							>État
							<select bind:value={form.status}>
								{#each Object.entries(statusLabels) as [value, label] (value)}
									<option {value}>{label}</option>
								{/each}
							</select>
						</label>
						{#if mode}
							<button type="button" disabled={saving} onclick={fileAndNext} title="Ctrl+Entrée"
								>{mode === 'inbox' ? 'Classer et suivant' : 'Valider et suivant'}</button
							>
							<button class="secondary" disabled={saving}>Enregistrer</button>
						{:else}
							<button disabled={saving}>Enregistrer</button>
							{#if form.status !== 'filed'}
								<button type="button" class="secondary" disabled={saving} onclick={() => save('filed')}
									>Enregistrer et classer</button
								>
							{/if}
						{/if}
					</div>
				{:else}
					<p class="muted">État : {statusLabels[doc.status]}</p>
				{/if}
			</form>

			{#if !doc.deleted_at}
				<DocumentDeadlines documentId={doc.id} {canWrite} version={doc.updated_at} />
			{/if}

			{#if qr}
				<div class="card">
					<h2>QR-facture</h2>
					<dl class="qr">
						<dt>Créancier</dt>
						<dd>{qr.creditor.name}<br /><span class="muted">{qr.creditor.address.join(', ')}</span></dd>
						<dt>Compte</dt>
						<dd><code>{formatIban(qr.iban)}</code></dd>
						<dt>Montant</dt>
						<dd>{qr.amount ? `${qr.currency} ${qr.amount}` : 'libre'}</dd>
						{#if qr.reference}<dt>Référence</dt><dd><code>{qr.reference}</code></dd>{/if}
						{#if qr.message}<dt>Communication</dt><dd>{qr.message}</dd>{/if}
						{#if qr.debtor}<dt>Payable par</dt><dd>{qr.debtor.name}</dd>{/if}
					</dl>
				</div>
			{/if}

			{#if !doc.deleted_at}
				<RereadPanel documentId={doc.id} {canWrite} {ai} version={doc.updated_at} onchanged={load} />
			{/if}

			{#if doc.content}
				<details class="card text">
					<summary>Texte extrait ({doc.content.length.toLocaleString('fr-CH')} caractères)</summary>
					<pre>{doc.content}</pre>
				</details>
			{/if}

			<div class="card">
				<h2>Fichiers</h2>
				<ul class="plain">
					{#each doc.files as f, i (f.id)}
						<li class="row">
							<span>{i + 1}. {f.original_name}</span>
							<span class="muted">{formatSize(f.size)}</span>
							{#if f.ocr_name}<span class="badge">OCR</span>{/if}
							{#if f.process_error}<span class="badge err" title={f.process_error}>erreur</span>{/if}
							{#if !readonly && doc.files.length > 1}
								<button class="secondary small" onclick={() => detach(f.id, f.original_name)}>Détacher</button>
								<button class="danger small" onclick={() => removeFile(f.id, f.original_name)}>Retirer</button>
							{/if}
						</li>
					{/each}
				</ul>
				{#if !readonly}
					<button class="secondary small" onclick={() => fileInput?.click()}>Ajouter des fichiers</button>
					<button class="secondary small" onclick={reprocess} disabled={doc.processing === 'pending'}
						>Relancer le traitement</button
					>
					{#if ai?.enabled && doc.status !== 'filed'}
						<button
							class="secondary small"
							onclick={aiSuggest}
							disabled={aiBusy || doc.processing === 'pending'}
							title="Le texte lu du document (tronqué) est envoyé à {ai.provider}, jamais le fichier."
							>{aiBusy ? 'Proposition en cours…' : 'Proposer un classement par l’IA'}</button
						>
					{/if}
					{#if canSplit}
						<button
							class="secondary small"
							onclick={() => {
								splitCuts = [];
								splitting = true;
							}}
							disabled={doc.processing === 'pending'}>Découper…</button
						>
					{/if}
					<input bind:this={fileInput} type="file" multiple hidden onchange={(e) => addFiles(e.currentTarget.files)} />
					<div class="suggest merge">
						<input
							placeholder="Fusionner avec un autre document (titre)…"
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
			</div>

			<div class="card">
				<h2>Dossiers</h2>
				{#if doc.folders.length}
					<ul class="plain">
						{#each doc.folders as f (f.id)}
							{@const content = folderContents[f.id]}
							<li>
								<details class="folder" ontoggle={(e) => toggleFolder(e, f.id)}>
									<summary class="row">
										<span class="folder-title">{f.title}</span>
										<a href="/dossiers/{f.id}" class="small">Ouvrir le dossier</a>
										{#if !readonly}
											<button
												class="secondary small"
												onclick={(e) => {
													e.preventDefault();
													act(api.delete(`/folders/${f.id}/documents/${id}`), 'Retiré du dossier.');
												}}>Retirer</button
											>
										{/if}
									</summary>
									{#if content === 'loading' || content === undefined}
										<p class="muted small">Chargement…</p>
									{:else if content === 'error'}
										<p class="error small">Impossible de charger le dossier.</p>
									{:else if content.length <= 1}
										<p class="muted small">Aucun autre document dans ce dossier.</p>
									{:else}
										<ol class="folder-docs">
											{#each content as d (d.id)}
												<li class:current={d.id === id}>
													{#if d.id === id}
														<strong>{d.title}</strong> <span class="muted small">(ce document)</span>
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
					<p class="muted">Dans aucun dossier.</p>
				{/if}
				{#if !readonly && folders.length}
					<div class="row nowrap">
						<select bind:value={folderChoice} aria-label="Dossier">
							<option value="">Ajouter à un dossier…</option>
							{#each folders.filter((f) => !doc?.folders.some((x) => x.id === f.id)) as f (f.id)}
								<option value={f.id}>{f.title}</option>
							{/each}
						</select>
						<button class="secondary small" disabled={!folderChoice} onclick={addToFolder}>Ajouter</button>
					</div>
				{/if}
			</div>

			{#if doc.shipment.length}
				<div class="card">
					<h2>Même envoi</h2>
					<p class="muted small">Documents reçus ou expédiés avec celui-ci, quels que soient leurs dossiers.</p>
					<ul class="plain">
						{#each doc.shipment as m (m.id)}
							<li>
								<a href={mode ? queue.queueUrl(mode, m.id) : `/documents/${m.id}`}>{m.title}</a>
								{#if m.document_date}<span class="muted small"> · {formatDay(m.document_date)}</span>{/if}
							</li>
						{/each}
					</ul>
					{#if !readonly}
						<button
							type="button"
							class="secondary small"
							onclick={() => act(api.delete(`/documents/${id}/shipment`), 'Retiré de l’envoi.')}
							>Retirer ce document de l’envoi</button
						>
					{/if}
				</div>
			{/if}

			<div class="card">
				<h2>Documents liés</h2>
				{#if doc.links.length}
					<ul class="plain">
						{#each doc.links as l (l.document_id)}
							<li class="row">
								<a href="/documents/{l.document_id}">{l.title}</a>
								{#if l.note}<span class="muted">{l.note}</span>{/if}
								{#if !readonly}
									<button
										class="secondary small"
										onclick={() => act(api.delete(`/documents/${id}/links/${l.document_id}`), 'Lien retiré.')}
										>Retirer</button
									>
								{/if}
							</li>
						{/each}
					</ul>
				{:else}
					<p class="muted">Aucun lien.</p>
				{/if}
				{#if !readonly}
					<div class="suggest">
						<input placeholder="Lier à un document (titre)…" bind:value={linkSearch} oninput={searchLinks} />
						{#if linkResults.length}
							<ul>
								{#each linkResults as d (d.id)}
									<li><button type="button" onclick={() => addLink(d.id)}>{d.title}</button></li>
								{/each}
							</ul>
						{/if}
					</div>
				{/if}
			</div>

			<p class="muted small">
				Ajouté le {formatDate(doc.created_at)} · modifié le {formatDate(doc.updated_at)} · source : {doc.source}
				{#each originGroups(doc.external_refs) as [system, ids] (system)}
					· {system === 'mayan' ? 'Mayan' : system} n° {ids.join(', ')}
				{/each}
			</p>
			{#if canWrite && !doc.deleted_at}
				<button class="danger" onclick={trash}>Mettre à la corbeille</button>
			{/if}
		</section>
	</div>
	{/if}
{:else if !error}
	<p class="muted">Chargement…</p>
{/if}

{#snippet badge(key: string, still: boolean)}
	{#if suggested[key] && still}
		<span class="sugg" title={suggested[key]}>suggéré · {suggested[key]}</span>
	{/if}
{/snippet}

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
	.review table {
		width: 100%;
	}
	.review h2 {
		margin-top: 0;
	}
	.folder summary {
		cursor: pointer;
		align-items: center;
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
	@media (max-width: 900px) {
		.layout {
			grid-template-columns: 1fr;
		}
	}
	.preview {
		position: sticky;
		top: 1rem;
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
	.sugg {
		display: inline-block;
		margin-left: 0.3rem;
		padding: 0 0.4rem;
		border-radius: 4px;
		font-size: 0.75rem;
		font-weight: normal;
		background: color-mix(in srgb, var(--accent) 15%, transparent);
		color: var(--accent);
	}
	.new-corr {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 0.4rem;
		margin-top: 0.3rem;
		font-weight: normal;
		font-size: 0.9rem;
	}
	.sugg-note {
		font-size: 0.85rem;
		color: var(--muted);
	}
	.sugg-note .sugg {
		margin: 0 0.3rem 0 0;
	}
	.badge.err {
		border-color: var(--danger);
		color: var(--danger);
	}
	.qr {
		display: grid;
		grid-template-columns: auto 1fr;
		gap: 0.25rem 0.75rem;
		margin: 0;
	}
	.qr dt {
		color: var(--muted);
	}
	.qr dd {
		margin: 0;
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
	.inline {
		display: flex;
		align-items: center;
		gap: 0.4rem;
		margin: 0;
	}
	.inline select {
		margin: 0;
		width: auto;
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
