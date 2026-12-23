<script lang="ts">
	import {
		api,
		ask,
		catalog,
		errorMessage,
		fieldKindLabels,
		type Category,
		type CategoryField,
		type Correspondent,
		ruleKindLabels,
		session,
		SourcesSettings,
		BackupSettings,
		MailSettings,
		SemanticSettings,
		AiSettings,
		RenderingSettings,
		ClassificationSettings,
		type Field,
		type FieldKind,
		type Rule,
		type RuleKind,
		type Tag
	} from '#lib';

	type Tab =
		| 'categories'
		| 'fields'
		| 'correspondents'
		| 'tags'
		| 'rules'
		| 'sources'
		| 'backups'
		| 'mail'
		| 'semantic'
		| 'classification'
		| 'ai'
		| 'rendering';
	let tabs = $derived<[Tab, string][]>([
		['categories', 'Catégories'],
		['fields', 'Champs'],
		['correspondents', 'Correspondants'],
		['tags', 'Étiquettes'],
		['rules', 'Règles'],
		...(session.user?.role === 'admin'
			? ([
					['sources', 'Sources'],
					['backups', 'Sauvegardes'],
					['mail', 'E-mail'],
					['semantic', 'Recherche par le sens'],
					['classification', 'Classement automatique'],
					['ai', 'Classification par l’IA'],
					['rendering', 'Pages générées']
				] as [Tab, string][])
			: [])
	]);

	// --- Règles de suggestion ---
	let rules = $state<Rule[]>([]);
	async function loadRules() {
		try {
			rules = await api.get<Rule[]>('/rules');
		} catch (e) {
			error = errorMessage(e);
		}
	}
	$effect(() => {
		if (tab === 'rules') loadRules();
	});
	type RuleForm = {
		id: string | null;
		name: string;
		kind: RuleKind;
		pattern: string;
		category_id: string;
		correspondent_id: string;
		tag_ids: string[];
		enabled: boolean;
		confidence: number;
	};
	let ruleEdit = $state<RuleForm | null>(null);
	function editRule(r?: Rule) {
		ruleEdit = r
			? {
					id: r.id,
					name: r.name,
					kind: r.kind,
					pattern: r.pattern,
					category_id: r.category_id ?? '',
					correspondent_id: r.correspondent_id ?? '',
					tag_ids: [...r.tag_ids],
					enabled: r.enabled,
					confidence: r.confidence
				}
			: {
					id: null,
					name: '',
					kind: 'keyword',
					pattern: '',
					category_id: '',
					correspondent_id: '',
					tag_ids: [],
					enabled: true,
					confidence: 75
				};
	}
	async function saveRule(e: SubmitEvent) {
		e.preventDefault();
		if (!ruleEdit) return;
		const body = {
			...ruleEdit,
			category_id: ruleEdit.category_id || null,
			correspondent_id: ruleEdit.correspondent_id || null
		};
		const ok = await run(
			ruleEdit.id ? api.put(`/rules/${ruleEdit.id}`, body) : api.post('/rules', body),
			'Règle enregistrée. Elle s’applique aux prochains documents traités ; pour les documents non confirmés, réappliquez les règles.'
		);
		if (ok) {
			ruleEdit = null;
			loadRules();
		}
	}
	async function removeRule(r: Rule) {
		const ok = await ask({ title: `Supprimer la règle « ${r.name} » ?`, confirmLabel: 'Supprimer', danger: true });
		if (ok && (await run(api.delete(`/rules/${r.id}`), 'Règle supprimée.'))) loadRules();
	}
	// Réappliquer les règles aux documents non confirmés : aperçu, puis tâche de fond.
	let reapplyCount = $state<number | null>(null);
	async function previewReapply() {
		error = '';
		notice = '';
		try {
			reapplyCount = (await api.get<{ documents: number }>('/rules/reapply')).documents;
		} catch (e) {
			error = errorMessage(e);
		}
	}
	async function reapply() {
		const n = reapplyCount;
		reapplyCount = null;
		await run(
			api.post('/rules/reapply'),
			`Règles réappliquées en tâche de fond à ${n} document${n === 1 ? '' : 's'} non confirmé${n === 1 ? '' : 's'}.`
		);
	}
	let onlyAuto = $state(false);

	function ruleTargets(r: Rule): string {
		const parts = [];
		if (r.category_id) parts.push(catalog.category(r.category_id)?.name ?? '?');
		if (r.correspondent_id) parts.push(catalog.correspondent(r.correspondent_id)?.name ?? '?');
		for (const t of r.tag_ids) parts.push(catalog.tag(t)?.name ?? '?');
		return parts.join(' · ');
	}
	let tab = $state<Tab>('categories');
	let error = $state('');
	let notice = $state('');

	$effect(() => {
		catalog.load(true).catch((e) => (error = errorMessage(e)));
	});

	async function run(p: Promise<unknown>, text: string) {
		error = '';
		notice = '';
		try {
			await p;
			notice = text;
			await catalog.load(true);
			return true;
		} catch (e) {
			error = errorMessage(e);
			return false;
		}
	}

	/** Confirme puis exécute une suppression. */
	async function remove(name: string, count: number, path: string, done: string, detail = '') {
		const docs = count ? `${count} document${count > 1 ? 's' : ''} concerné${count > 1 ? 's' : ''}. ` : '';
		const ok = await ask({
			title: `Supprimer « ${name} » ?`,
			message: (docs + detail).trim() || undefined,
			confirmLabel: 'Supprimer',
			danger: true
		});
		if (ok) await run(api.delete(path), done);
	}

	// --- Catégories ---
	let catEdit = $state<{
		id: string | null;
		name: string;
		description: string;
		fields: CategoryField[];
	} | null>(null);
	function editCategory(c?: Category) {
		catEdit = c
			? {
					id: c.id,
					name: c.name,
					description: c.description ?? '',
					fields: c.fields.map((f) => ({ ...f }))
				}
			: { id: null, name: '', description: '', fields: [] };
	}
	function toggleField(fid: string) {
		if (!catEdit) return;
		catEdit.fields = catEdit.fields.some((f) => f.field_id === fid)
			? catEdit.fields.filter((f) => f.field_id !== fid)
			: [...catEdit.fields, { field_id: fid, required: false }];
	}
	async function saveCategory(e: SubmitEvent) {
		e.preventDefault();
		if (!catEdit) return;
		const body = {
			name: catEdit.name,
			description: catEdit.description.trim() || null,
			fields: catEdit.fields
		};
		const ok = await run(
			catEdit.id ? api.put(`/categories/${catEdit.id}`, body) : api.post('/categories', body),
			'Catégorie enregistrée.'
		);
		if (ok) catEdit = null;
	}

	// --- Champs ---
	let fieldEdit = $state<{
		id: string | null;
		name: string;
		kind: FieldKind;
		choices: string;
		currency: string;
		deadline: boolean;
		remind_days: number;
	} | null>(null);
	function editField(f?: Field) {
		fieldEdit = f
			? {
					id: f.id,
					name: f.name,
					kind: f.kind,
					choices: (f.options.choices ?? []).join('\n'),
					currency: f.options.currency ?? 'CHF',
					deadline: !!f.options.deadline,
					remind_days: f.options.remind_days ?? 7
				}
			: { id: null, name: '', kind: 'text', choices: '', currency: 'CHF', deadline: false, remind_days: 7 };
	}
	async function saveField(e: SubmitEvent) {
		e.preventDefault();
		if (!fieldEdit) return;
		const options =
			fieldEdit.kind === 'select'
				? { choices: fieldEdit.choices.split('\n').map((s) => s.trim()).filter(Boolean) }
				: fieldEdit.kind === 'monetary'
					? { currency: fieldEdit.currency }
					: fieldEdit.kind === 'date' && fieldEdit.deadline
						? { deadline: true, remind_days: Number(fieldEdit.remind_days) }
						: {};
		const body = { name: fieldEdit.name, kind: fieldEdit.kind, options };
		const ok = await run(
			fieldEdit.id ? api.put(`/fields/${fieldEdit.id}`, body) : api.post('/fields', body),
			'Champ enregistré.'
		);
		if (ok) fieldEdit = null;
	}

	// --- Correspondants ---
	let corrEdit = $state<{ id: string | null; name: string; notes: string; aliases: string } | null>(null);
	let mergeTarget = $state('');
	function editCorrespondent(c?: Correspondent) {
		mergeTarget = '';
		corrEdit = c
			? { id: c.id, name: c.name, notes: c.notes, aliases: c.aliases.join('\n') }
			: { id: null, name: '', notes: '', aliases: '' };
	}
	async function saveCorrespondent(e: SubmitEvent) {
		e.preventDefault();
		if (!corrEdit) return;
		const body = {
			name: corrEdit.name,
			notes: corrEdit.notes,
			aliases: corrEdit.aliases.split('\n').map((s) => s.trim()).filter(Boolean)
		};
		const ok = await run(
			corrEdit.id ? api.put(`/correspondents/${corrEdit.id}`, body) : api.post('/correspondents', body),
			'Correspondant enregistré.'
		);
		if (ok) corrEdit = null;
	}
	async function mergeCorrespondent() {
		if (!corrEdit?.id || !mergeTarget) return;
		const target = catalog.correspondent(mergeTarget);
		const confirmed = await ask({
			title: 'Fusionner les correspondants ?',
			message: `« ${corrEdit.name} » sera fusionné dans « ${target?.name} » : ses documents lui seront réattribués et son nom deviendra un alias.`,
			confirmLabel: 'Fusionner'
		});
		if (!confirmed) return;
		const ok = await run(
			api.post(`/correspondents/${corrEdit.id}/merge`, { target_id: mergeTarget }),
			'Correspondants fusionnés.'
		);
		if (ok) corrEdit = null;
	}

	// --- Étiquettes ---
	let tagEdit = $state<{
		id: string | null;
		name: string;
		color: string;
		useColor: boolean;
		technical: boolean;
	} | null>(null);
	let tagMerge = $state('');
	let tagFilter = $state('');
	let tagGroups = $derived.by(() => {
		const groups = new Map<string, Tag[]>();
		const f = tagFilter.trim().toLowerCase();
		for (const t of catalog.tags) {
			if (f && !t.name.toLowerCase().includes(f)) continue;
			const k = t.family ?? '';
			groups.set(k, [...(groups.get(k) ?? []), t]);
		}
		return [...groups.entries()].sort(([a], [b]) => (a === '' ? 1 : b === '' ? -1 : a.localeCompare(b)));
	});
	function editTag(t?: Tag) {
		tagMerge = '';
		tagEdit = t
			? { id: t.id, name: t.name, color: t.color ?? '#2f5d8a', useColor: !!t.color, technical: t.technical }
			: { id: null, name: '', color: '#2f5d8a', useColor: false, technical: false };
	}
	async function saveTag(e: SubmitEvent) {
		e.preventDefault();
		if (!tagEdit) return;
		const body = {
			name: tagEdit.name,
			color: tagEdit.useColor ? tagEdit.color : null,
			technical: tagEdit.technical
		};
		const ok = await run(
			tagEdit.id ? api.put(`/tags/${tagEdit.id}`, body) : api.post('/tags', body),
			'Étiquette enregistrée.'
		);
		if (ok) tagEdit = null;
	}
	async function mergeTag() {
		if (!tagEdit?.id || !tagMerge) return;
		const target = catalog.tag(tagMerge);
		const confirmed = await ask({
			title: 'Fusionner les étiquettes ?',
			message: `Les documents portant « ${tagEdit.name} » recevront « ${target?.name} », puis « ${tagEdit.name} » sera supprimée.`,
			confirmLabel: 'Fusionner'
		});
		if (!confirmed) return;
		const ok = await run(api.post(`/tags/${tagEdit.id}/merge`, { target_id: tagMerge }), 'Étiquettes fusionnées.');
		if (ok) tagEdit = null;
	}
</script>

<svelte:head>
	<title>Paramètres · Gedeon</title>
</svelte:head>

<h1>Paramètres du classement</h1>

<div class="tabs">
	{#each tabs as [key, label] (key)}
		<button class:active={tab === key} onclick={() => (tab = key)}>{label}</button>
	{/each}
</div>

{#if error}<p class="error">{error}</p>{/if}
{#if notice}<p class="success">{notice}</p>{/if}

{#if tab === 'categories'}
	<p class="muted">
		La catégorie dit <em>ce qu’est</em> un document (facture, contrat…). Chaque document en a une seule ;
		elle détermine les champs proposés.
	</p>
	{#if catEdit}
		<form class="card" onsubmit={saveCategory}>
			<label>Nom <input bind:value={catEdit.name} required maxlength="100" /></label>
			<label
				>Description (facultative)
				<textarea rows="2" bind:value={catEdit.description} maxlength="300"></textarea>
			</label>
			<p class="muted small">
				Ce que recouvre la catégorie, surtout face à une catégorie voisine (par exemple : « communication
				collective non nominative, comme une circulaire d’école »). Transmise à l’IA avec le catalogue ;
				300 caractères au plus, sur une ligne.
			</p>
			<span class="label">Champs proposés</span>
			<ul class="plain">
				{#each catalog.fields as f (f.id)}
					{@const sel = catEdit.fields.find((x) => x.field_id === f.id)}
					<li class="row">
						<label class="inline"
							><input type="checkbox" checked={!!sel} onchange={() => toggleField(f.id)} />{f.name}</label
						>
						<span class="muted">{fieldKindLabels[f.kind]}</span>
						{#if sel}
							<label class="inline muted"
								><input type="checkbox" bind:checked={sel.required} />obligatoire pour classer</label
							>
							{#if f.options.deadline}
								<label class="inline muted"
									>rappel
									<input
										type="number"
										class="days"
										min="0"
										max="365"
										placeholder={String(f.options.remind_days ?? 7)}
										value={sel.remind_days ?? ''}
										oninput={(e) =>
											(sel.remind_days = e.currentTarget.value === '' ? null : Number(e.currentTarget.value))}
									/>
									jours avant (vide : réglage du champ)</label
								>
							{/if}
						{/if}
					</li>
				{/each}
			</ul>
			<div class="row">
				<button>Enregistrer</button>
				<button type="button" class="secondary" onclick={() => (catEdit = null)}>Annuler</button>
			</div>
		</form>
	{:else}
		<button onclick={() => editCategory()}>Nouvelle catégorie</button>
	{/if}
	<div class="card table-wrap">
		<table>
			<thead><tr><th>Nom</th><th>Champs</th><th>Documents</th><th></th></tr></thead>
			<tbody>
				{#each catalog.categories as c (c.id)}
					<tr>
						<td>
							{c.name}
							{#if c.description}<div class="muted small">{c.description}</div>{/if}
						</td>
						<td class="muted">
							{c.fields
								.map((f) => (catalog.field(f.field_id)?.name ?? '?') + (f.required ? ' *' : ''))
								.join(', ')}
						</td>
						<td>{c.document_count}</td>
						<td>
							<div class="row">
								<button class="secondary small" onclick={() => editCategory(c)}>Modifier</button>
								<button
									class="danger small"
									onclick={() =>
										remove(
											c.name,
											c.document_count,
											`/categories/${c.id}`,
											'Catégorie supprimée.',
											'Ils deviendront « sans catégorie ».'
										)}>Supprimer</button
								>
							</div>
						</td>
					</tr>
				{/each}
			</tbody>
		</table>
	</div>
{:else if tab === 'fields'}
	<p class="muted">
		Les champs personnalisés complètent un document (montant, numéro de contrat, échéance…). On les associe
		aux catégories.
	</p>
	{#if fieldEdit}
		<form class="card" onsubmit={saveField}>
			<div class="grid2">
				<label>Nom <input bind:value={fieldEdit.name} required maxlength="100" /></label>
				<label
					>Type
					<select bind:value={fieldEdit.kind} disabled={!!fieldEdit.id}>
						{#each Object.entries(fieldKindLabels) as [k, l] (k)}<option value={k}>{l}</option>{/each}
					</select>
				</label>
			</div>
			{#if fieldEdit.kind === 'select'}
				<label>Choix (un par ligne) <textarea rows="4" bind:value={fieldEdit.choices}></textarea></label>
			{:else if fieldEdit.kind === 'monetary'}
				<label>Devise <input bind:value={fieldEdit.currency} maxlength="3" /></label>
			{:else if fieldEdit.kind === 'date'}
				<label class="inline"
					><input type="checkbox" bind:checked={fieldEdit.deadline} /> Échéance : apparaît dans « Échéances à venir »
					et fait l’objet d’un rappel par e-mail</label
				>
				{#if fieldEdit.deadline}
					<label
						>Rappel (jours avant la date)
						<input type="number" min="0" max="365" bind:value={fieldEdit.remind_days} required />
					</label>
				{/if}
			{/if}
			<div class="row">
				<button>Enregistrer</button>
				<button type="button" class="secondary" onclick={() => (fieldEdit = null)}>Annuler</button>
			</div>
		</form>
	{:else}
		<button onclick={() => editField()}>Nouveau champ</button>
	{/if}
	<div class="card table-wrap">
		<table>
			<thead><tr><th>Nom</th><th>Type</th><th></th></tr></thead>
			<tbody>
				{#each catalog.fields as f (f.id)}
					<tr>
						<td>{f.name}</td>
						<td class="muted">
							{fieldKindLabels[f.kind]}
							{#if f.options.currency}({f.options.currency}){/if}
							{#if f.options.deadline}· échéance, rappel {f.options.remind_days} j avant{/if}
							{#if f.options.choices}: {f.options.choices.join(', ')}{/if}
						</td>
						<td>
							<div class="row">
								<button class="secondary small" onclick={() => editField(f)}>Modifier</button>
								<button
									class="danger small"
									onclick={() =>
										remove(
											f.name,
											0,
											`/fields/${f.id}`,
											'Champ supprimé.',
											'Toutes les valeurs de ce champ seront effacées des documents.'
										)}>Supprimer</button
								>
							</div>
						</td>
					</tr>
				{/each}
			</tbody>
		</table>
	</div>
{:else if tab === 'correspondents'}
	<p class="muted">
		Le correspondant est l’émetteur ou le destinataire d’un document. Les alias (variantes du nom) servent au
		classement automatique. Le créancier d’une QR-facture absent de la liste est créé automatiquement : revoyez-le
		puis enregistrez-le pour retirer la marque.
	</p>
	{#if corrEdit}
		<form class="card" onsubmit={saveCorrespondent}>
			<label>Nom <input bind:value={corrEdit.name} required maxlength="200" /></label>
			<div class="grid2">
				<label>Alias (un par ligne) <textarea rows="3" bind:value={corrEdit.aliases}></textarea></label>
				<label>Notes <textarea rows="3" bind:value={corrEdit.notes}></textarea></label>
			</div>
			<div class="row">
				<button>Enregistrer</button>
				<button type="button" class="secondary" onclick={() => (corrEdit = null)}>Annuler</button>
			</div>
			{#if corrEdit.id}
				<div class="row merge">
					<select bind:value={mergeTarget} aria-label="Fusionner dans">
						<option value="">Fusionner dans…</option>
						{#each catalog.correspondents.filter((c) => c.id !== corrEdit?.id) as c (c.id)}
							<option value={c.id}>{c.name}</option>
						{/each}
					</select>
					<button type="button" class="secondary small" disabled={!mergeTarget} onclick={mergeCorrespondent}
						>Fusionner</button
					>
				</div>
			{/if}
		</form>
	{:else}
		<div class="row">
			<button onclick={() => editCorrespondent()}>Nouveau correspondant</button>
			<label class="inline"
				><input type="checkbox" bind:checked={onlyAuto} />Créés automatiquement seulement ({catalog.correspondents.filter(
					(c) => c.auto_created
				).length})</label
			>
		</div>
	{/if}
	<div class="card table-wrap">
		<table>
			<thead><tr><th>Nom</th><th>Alias</th><th>Documents</th><th></th></tr></thead>
			<tbody>
				{#each catalog.correspondents.filter((c) => !onlyAuto || c.auto_created) as c (c.id)}
					<tr>
						<td
							><a href="/documents?correspondent_id={c.id}">{c.name}</a>
							{#if c.auto_created}<span
									class="badge"
									title="Créé par Gedeon (QR-facture ou IA) ; la marque disparaît une fois le correspondant modifié."
									>créé automatiquement</span
								>{/if}</td
						>
						<td class="muted">{c.aliases.join(', ')}</td>
						<td>{c.document_count}</td>
						<td>
							<div class="row">
								<button class="secondary small" onclick={() => editCorrespondent(c)}>Modifier</button>
								<button
									class="danger small"
									onclick={() =>
										remove(c.name, c.document_count, `/correspondents/${c.id}`, 'Correspondant supprimé.')}
									>Supprimer</button
								>
							</div>
						</td>
					</tr>
				{:else}
					<tr><td colspan="4" class="muted">Aucun correspondant.</td></tr>
				{/each}
			</tbody>
		</table>
	</div>
{:else if tab === 'sources'}
	<SourcesSettings />
{:else if tab === 'backups'}
	<BackupSettings />
{:else if tab === 'mail'}
	<MailSettings />
{:else if tab === 'semantic'}
	<SemanticSettings />
{:else if tab === 'classification'}
	<ClassificationSettings />
{:else if tab === 'ai'}
	<AiSettings />
{:else if tab === 'rendering'}
	<RenderingSettings />
{:else if tab === 'rules'}
	<p class="muted">
		Les règles proposent une catégorie, un correspondant ou des étiquettes quand un document est traité, avec
		leur confiance. Une règle modifiée ne s’applique qu’aux prochains documents traités, sauf si un administrateur
		la réapplique aux documents non confirmés. Les correspondants sont aussi reconnus par leur nom et leurs
		alias, sans règle.
	</p>
	{#if ruleEdit}
		<form class="card" onsubmit={saveRule}>
			<div class="grid2">
				<label>Nom <input bind:value={ruleEdit.name} required maxlength="100" /></label>
				<label
					>Type
					<select bind:value={ruleEdit.kind}>
						{#each Object.entries(ruleKindLabels) as [k, l] (k)}<option value={k}>{l}</option>{/each}
					</select>
				</label>
			</div>
			<label
				>{ruleEdit.kind === 'keyword'
					? 'Mot ou expression (sans tenir compte des accents ni des majuscules)'
					: ruleEdit.kind === 'regex'
						? 'Expression régulière (insensible à la casse)'
						: 'IBAN du créancier (QR-facture ou texte)'}
				<input bind:value={ruleEdit.pattern} required maxlength="500" />
			</label>
			<div class="grid2">
				<label
					>Catégorie proposée
					<select bind:value={ruleEdit.category_id}>
						<option value="">—</option>
						{#each catalog.categories as c (c.id)}<option value={c.id}>{c.name}</option>{/each}
					</select>
				</label>
				<label
					>Correspondant proposé
					<select bind:value={ruleEdit.correspondent_id}>
						<option value="">—</option>
						{#each catalog.correspondents as c (c.id)}<option value={c.id}>{c.name}</option>{/each}
					</select>
				</label>
			</div>
			<label
				>Étiquettes proposées
				<select multiple bind:value={ruleEdit.tag_ids} size="5">
					{#each catalog.tags as t (t.id)}<option value={t.id}>{t.name}</option>{/each}
				</select>
			</label>
			<label
				>Confiance (%)
				<input type="number" min="50" max="100" step="1" bind:value={ruleEdit.confidence} required />
				<span class="muted small"
					>Score des valeurs proposées par la règle : 75 % par défaut. À 85 % et plus, elles peuvent suffire à
					l’auto-confirmation.</span
				>
			</label>
			<label class="inline"><input type="checkbox" bind:checked={ruleEdit.enabled} />Active</label>
			<div class="row">
				<button>Enregistrer</button>
				<button type="button" class="secondary" onclick={() => (ruleEdit = null)}>Annuler</button>
			</div>
		</form>
	{:else}
		<div class="row">
			<button onclick={() => editRule()}>Nouvelle règle</button>
			{#if session.user?.role === 'admin'}
				<button class="secondary" onclick={previewReapply}>Réappliquer les règles aux documents non confirmés…</button>
			{/if}
		</div>
		{#if reapplyCount !== null}
			<div class="card info row">
				<span
					>{reapplyCount} document{reapplyCount === 1 ? '' : 's'} non confirmé{reapplyCount === 1 ? '' : 's'} :
					leurs propositions de Gedeon seront recalculées en tâche de fond. Les documents confirmés ne changent pas.</span
				>
				<button disabled={reapplyCount === 0} onclick={reapply}>Réappliquer</button>
				<button class="secondary" onclick={() => (reapplyCount = null)}>Annuler</button>
			</div>
		{/if}
	{/if}
	<div class="card table-wrap">
		<table>
			<thead><tr><th>Nom</th><th>Condition</th><th>Propose</th><th>Confiance</th><th></th></tr></thead>
			<tbody>
				{#each rules as r (r.id)}
					<tr class:disabled={!r.enabled}>
						<td>{r.name}{r.enabled ? '' : ' (inactive)'}</td>
						<td><span class="muted">{ruleKindLabels[r.kind]} :</span> <code>{r.pattern}</code></td>
						<td>{ruleTargets(r)}</td>
						<td>{r.confidence} %</td>
						<td>
							<div class="row">
								<button class="secondary small" onclick={() => editRule(r)}>Modifier</button>
								<button class="danger small" onclick={() => removeRule(r)}>Supprimer</button>
							</div>
						</td>
					</tr>
				{:else}
					<tr><td colspan="5" class="muted">Aucune règle.</td></tr>
				{/each}
			</tbody>
		</table>
	</div>
{:else}
	<p class="muted">
		Les étiquettes sont libres et cumulables. Un préfixe suivi de « : » crée une famille
		(ex. <code>Impôts:2025</code>, <code>Personne:Marie</code>).
	</p>
	{#if tagEdit}
		<form class="card" onsubmit={saveTag}>
			<div class="grid2">
				<label>Nom <input bind:value={tagEdit.name} required maxlength="100" /></label>
				<div>
					<label class="inline"><input type="checkbox" bind:checked={tagEdit.useColor} />Couleur</label>
					{#if tagEdit.useColor}<input type="color" bind:value={tagEdit.color} />{/if}
				</div>
			</div>
			<label class="inline"
				><input type="checkbox" bind:checked={tagEdit.technical} />Étiquette technique (provenance d’un import, par
				exemple) : ignorée par le garde-fou de l’auto-confirmation</label
			>
			<div class="row">
				<button>Enregistrer</button>
				<button type="button" class="secondary" onclick={() => (tagEdit = null)}>Annuler</button>
			</div>
			{#if tagEdit.id}
				<div class="row merge">
					<select bind:value={tagMerge} aria-label="Fusionner dans">
						<option value="">Fusionner dans…</option>
						{#each catalog.tags.filter((t) => t.id !== tagEdit?.id) as t (t.id)}
							<option value={t.id}>{t.name}</option>
						{/each}
					</select>
					<button type="button" class="secondary small" disabled={!tagMerge} onclick={mergeTag}
						>Fusionner</button
					>
				</div>
			{/if}
		</form>
	{:else}
		<div class="row">
			<button onclick={() => editTag()}>Nouvelle étiquette</button>
			<input class="filter" type="search" placeholder="Filtrer…" bind:value={tagFilter} />
		</div>
	{/if}
	{#each tagGroups as [family, tags] (family)}
		<div class="card">
			<h2>{family || 'Sans famille'}</h2>
			<div class="row">
				{#each tags as t (t.id)}
					<span class="tag" style:--tag={t.color}>
						<a href="/documents?tag_id={t.id}">{t.name}</a>
						<span class="muted">{t.document_count}</span>
						{#if t.technical}<span class="muted" title="Étiquette technique : ignorée par le garde-fou">⚙</span>{/if}
						<button aria-label="Modifier {t.name}" onclick={() => editTag(t)}>✎</button>
						<button
							aria-label="Supprimer {t.name}"
							onclick={() => remove(t.name, t.document_count, `/tags/${t.id}`, 'Étiquette supprimée.')}
							>×</button
						>
					</span>
				{/each}
			</div>
		</div>
	{:else}
		<p class="muted">Aucune étiquette.</p>
	{/each}
{/if}

<style>
	.label {
		font-weight: 500;
		display: block;
		margin-bottom: 0.25rem;
	}
	.plain {
		list-style: none;
		padding: 0;
		margin: 0 0 0.75rem;
	}
	.inline {
		display: inline-flex;
		align-items: center;
		margin: 0;
		font-weight: normal;
	}
	.merge {
		margin-top: 1rem;
		padding-top: 0.75rem;
		border-top: 1px solid var(--border);
	}
	.merge select {
		width: auto;
		margin: 0;
	}
	tr.disabled td {
		opacity: 0.6;
	}
	.filter {
		width: 14rem;
		margin: 0;
	}
	.tag a {
		color: inherit;
		text-decoration: none;
	}
	h2 {
		font-size: 1rem;
	}
	.card + .card,
	button + .card,
	.row + .card {
		margin-top: 1rem;
	}
	input.days {
		width: 5rem;
	}
</style>
