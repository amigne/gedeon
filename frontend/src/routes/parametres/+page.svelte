<script lang="ts">
	import {
		api,
		ask,
		catalog,
		errorMessage,
		fieldKindLabels,
		formatNumber,
		m,
		Rich,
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
		['categories', m.settings_categories()],
		['fields', m.settings_fields()],
		['correspondents', m.settings_correspondents()],
		['tags', m.common_tags()],
		['rules', m.settings_rules()],
		...(session.user?.role === 'admin'
			? ([
					['sources', m.settings_tab_sources()],
					['backups', m.settings_tab_backups()],
					['mail', m.settings_tab_mail()],
					['semantic', m.settings_tab_semantic()],
					['classification', m.settings_tab_classification()],
					['ai', m.settings_tab_ai()],
					['rendering', m.settings_tab_rendering()]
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
		const form = ruleEdit;
		if (!form) return;
		const body = {
			...form,
			category_id: form.category_id || null,
			correspondent_id: form.correspondent_id || null
		};
		const ok = await submit(
			form,
			() => (form.id ? api.put(`/rules/${form.id}`, body) : api.post('/rules', body)),
			m.settings_rule_saved()
		);
		if (ok) {
			if (ruleEdit === form) ruleEdit = null;
			loadRules();
		}
	}
	async function removeRule(r: Rule) {
		const ok = await ask({ title: m.settings_rule_delete_title({ name: r.name }), confirmLabel: m.common_delete(), danger: true });
		if (ok && (await run(api.delete(`/rules/${r.id}`), m.settings_rule_deleted()))) loadRules();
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
		await run(api.post('/rules/reapply'), m.settings_reapply_done({ n: n ?? 0 }));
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

	/** Forms being saved: a second submission is ignored (#345). */
	const saving = new WeakSet<object>();
	/** Sends `form`. The caller closes it only if it is still the open one. */
	async function submit(form: object, send: () => Promise<unknown>, text: string): Promise<boolean> {
		if (saving.has(form)) return false;
		saving.add(form);
		try {
			return await run(send(), text);
		} finally {
			saving.delete(form);
		}
	}

	/** Asks for confirmation, then deletes. */
	async function remove(name: string, count: number, path: string, done: string, detail = '') {
		const docs = count ? m.settings_docs_concerned({ n: count }) : '';
		const ok = await ask({
			title: m.settings_delete_title({ name }),
			message: [docs, detail].filter(Boolean).join(' ') || undefined,
			confirmLabel: m.common_delete(),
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
		const form = catEdit;
		if (!form) return;
		const body = {
			name: form.name,
			description: form.description.trim() || null,
			fields: form.fields
		};
		const ok = await submit(
			form,
			() => (form.id ? api.put(`/categories/${form.id}`, body) : api.post('/categories', body)),
			m.settings_category_saved()
		);
		if (ok && catEdit === form) catEdit = null;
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
		const form = fieldEdit;
		if (!form) return;
		const options =
			form.kind === 'select'
				? { choices: form.choices.split('\n').map((s) => s.trim()).filter(Boolean) }
				: form.kind === 'monetary'
					? { currency: form.currency }
					: form.kind === 'date' && form.deadline
						? { deadline: true, remind_days: Number(form.remind_days) }
						: {};
		const body = { name: form.name, kind: form.kind, options };
		const ok = await submit(
			form,
			() => (form.id ? api.put(`/fields/${form.id}`, body) : api.post('/fields', body)),
			m.settings_field_saved()
		);
		if (ok && fieldEdit === form) fieldEdit = null;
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
		const form = corrEdit;
		if (!form) return;
		const body = {
			name: form.name,
			notes: form.notes,
			aliases: form.aliases.split('\n').map((s) => s.trim()).filter(Boolean)
		};
		const ok = await submit(
			form,
			() => (form.id ? api.put(`/correspondents/${form.id}`, body) : api.post('/correspondents', body)),
			m.settings_correspondent_saved()
		);
		if (ok && corrEdit === form) corrEdit = null;
	}
	async function mergeCorrespondent() {
		const form = corrEdit;
		if (!form?.id || !mergeTarget) return;
		const target = catalog.correspondent(mergeTarget);
		const confirmed = await ask({
			title: m.settings_correspondents_merge_title(),
			message: m.settings_correspondents_merge_message({ name: form.name, target: target?.name ?? '?' }),
			confirmLabel: m.settings_merge()
		});
		if (!confirmed) return;
		const ok = await run(
			api.post(`/correspondents/${form.id}/merge`, { target_id: mergeTarget }),
			m.settings_correspondents_merged()
		);
		if (ok && corrEdit === form) corrEdit = null;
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
		// eslint-disable-next-line svelte/prefer-svelte-reactivity -- local, never read again after the return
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
		const form = tagEdit;
		if (!form) return;
		const body = {
			name: form.name,
			color: form.useColor ? form.color : null,
			technical: form.technical
		};
		const ok = await submit(
			form,
			() => (form.id ? api.put(`/tags/${form.id}`, body) : api.post('/tags', body)),
			m.settings_tag_saved()
		);
		if (ok && tagEdit === form) tagEdit = null;
	}
	async function mergeTag() {
		const form = tagEdit;
		if (!form?.id || !tagMerge) return;
		const target = catalog.tag(tagMerge);
		const confirmed = await ask({
			title: m.settings_tags_merge_title(),
			message: m.settings_tags_merge_message({ name: form.name, target: target?.name ?? '?' }),
			confirmLabel: m.settings_merge()
		});
		if (!confirmed) return;
		const ok = await run(api.post(`/tags/${form.id}/merge`, { target_id: tagMerge }), m.settings_tags_merged());
		if (ok && tagEdit === form) tagEdit = null;
	}
</script>

<svelte:head>
	<title>{m.common_page_title({ page: m.nav_settings() })}</title>
</svelte:head>

<h1>{m.settings_title()}</h1>

<div class="tabs">
	{#each tabs as [key, label] (key)}
		<button class:active={tab === key} onclick={() => (tab = key)}>{label}</button>
	{/each}
</div>

{#if error}<p class="error">{error}</p>{/if}
{#if notice}<p class="success">{notice}</p>{/if}

{#if tab === 'categories'}
	<p class="muted">
		<!-- Une seule phrase : les passages entre astérisques sont mis en italique. -->
		{#each m.settings_categories_intro().split('*') as part, i (i)}{#if i % 2}<em>{part}</em>{:else}{part}{/if}{/each}
	</p>
	{#if catEdit}
		<form class="card" onsubmit={saveCategory}>
			<label>{m.common_name()} <input bind:value={catEdit.name} required maxlength="100" /></label>
			<label
				>{m.settings_description()}
				<textarea rows="2" bind:value={catEdit.description} maxlength="300"></textarea>
			</label>
			<p class="muted small">
				{m.settings_description_help()}
			</p>
			<span class="label">{m.settings_offered_fields()}</span>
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
								><input type="checkbox" bind:checked={sel.required} />{m.settings_required_to_file()}</label
							>
							{#if f.options.deadline}
								<label class="inline muted"
									>{m.settings_remind_before()}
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
									{m.settings_remind_after()}</label
								>
							{/if}
						{/if}
					</li>
				{/each}
			</ul>
			<div class="row">
				<button>{m.common_save()}</button>
				<button type="button" class="secondary" onclick={() => (catEdit = null)}>{m.common_cancel()}</button>
			</div>
		</form>
	{:else}
		<button onclick={() => editCategory()}>{m.settings_category_new()}</button>
	{/if}
	<div class="card table-wrap">
		<table>
			<thead><tr><th>{m.common_name()}</th><th>{m.settings_fields()}</th><th>{m.common_documents()}</th><th></th></tr></thead>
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
								<button class="secondary small" onclick={() => editCategory(c)}>{m.common_edit()}</button>
								<button
									class="danger small"
									onclick={() =>
										remove(
											c.name,
											c.document_count,
											`/categories/${c.id}`,
											m.settings_category_deleted(),
											m.settings_category_delete_detail()
										)}>{m.common_delete()}</button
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
		{m.settings_fields_intro()}
	</p>
	{#if fieldEdit}
		<form class="card" onsubmit={saveField}>
			<div class="grid2">
				<label>{m.common_name()} <input bind:value={fieldEdit.name} required maxlength="100" /></label>
				<label
					>{m.settings_type()}
					<select bind:value={fieldEdit.kind} disabled={!!fieldEdit.id}>
						{#each Object.entries(fieldKindLabels) as [k, l] (k)}<option value={k}>{l}</option>{/each}
					</select>
				</label>
			</div>
			{#if fieldEdit.kind === 'select'}
				<label>{m.settings_choices()} <textarea rows="4" bind:value={fieldEdit.choices}></textarea></label>
			{:else if fieldEdit.kind === 'monetary'}
				<label>{m.settings_currency()} <input bind:value={fieldEdit.currency} maxlength="3" /></label>
			{:else if fieldEdit.kind === 'date'}
				<label class="inline"
					><input type="checkbox" bind:checked={fieldEdit.deadline} /> {m.settings_deadline_option()}</label
				>
				{#if fieldEdit.deadline}
					<label
						>{m.settings_reminder_days()}
						<input type="number" min="0" max="365" bind:value={fieldEdit.remind_days} required />
					</label>
				{/if}
			{/if}
			<div class="row">
				<button>{m.common_save()}</button>
				<button type="button" class="secondary" onclick={() => (fieldEdit = null)}>{m.common_cancel()}</button>
			</div>
		</form>
	{:else}
		<button onclick={() => editField()}>{m.settings_field_new()}</button>
	{/if}
	<div class="card table-wrap">
		<table>
			<thead><tr><th>{m.common_name()}</th><th>{m.settings_type()}</th><th></th></tr></thead>
			<tbody>
				{#each catalog.fields as f (f.id)}
					<tr>
						<td>{f.name}</td>
						<td class="muted">
							{fieldKindLabels[f.kind]}
							{#if f.options.currency}({f.options.currency}){/if}
							{#if f.options.deadline}{m.settings_field_deadline({ n: f.options.remind_days ?? '' })}{/if}
							{#if f.options.choices}: {f.options.choices.join(', ')}{/if}
						</td>
						<td>
							<div class="row">
								<button class="secondary small" onclick={() => editField(f)}>{m.common_edit()}</button>
								<button
									class="danger small"
									onclick={() =>
										remove(
											f.name,
											0,
											`/fields/${f.id}`,
											m.settings_field_deleted(),
											m.settings_field_delete_detail()
										)}>{m.common_delete()}</button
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
		{m.settings_correspondents_intro()}
	</p>
	{#if corrEdit}
		<form class="card" onsubmit={saveCorrespondent}>
			<label>{m.common_name()} <input bind:value={corrEdit.name} required maxlength="200" /></label>
			<div class="grid2">
				<label>{m.settings_aliases_lines()} <textarea rows="3" bind:value={corrEdit.aliases}></textarea></label>
				<label>{m.settings_notes()} <textarea rows="3" bind:value={corrEdit.notes}></textarea></label>
			</div>
			<div class="row">
				<button>{m.common_save()}</button>
				<button type="button" class="secondary" onclick={() => (corrEdit = null)}>{m.common_cancel()}</button>
			</div>
			{#if corrEdit.id}
				<div class="row merge">
					<select bind:value={mergeTarget} aria-label={m.settings_merge_into()}>
						<option value="">{m.settings_merge_into_option()}</option>
						{#each catalog.correspondents.filter((c) => c.id !== corrEdit?.id) as c (c.id)}
							<option value={c.id}>{c.name}</option>
						{/each}
					</select>
					<button type="button" class="secondary small" disabled={!mergeTarget} onclick={mergeCorrespondent}
						>{m.settings_merge()}</button
					>
				</div>
			{/if}
		</form>
	{:else}
		<div class="row">
			<button onclick={() => editCorrespondent()}>{m.settings_correspondent_new()}</button>
			<label class="inline"
				><input type="checkbox" bind:checked={onlyAuto} />{m.settings_auto_only({
					n: catalog.correspondents.filter((c) => c.auto_created).length
				})}</label
			>
		</div>
	{/if}
	<div class="card table-wrap">
		<table>
			<thead><tr><th>{m.common_name()}</th><th>{m.settings_aliases()}</th><th>{m.common_documents()}</th><th></th></tr></thead>
			<tbody>
				{#each catalog.correspondents.filter((c) => !onlyAuto || c.auto_created) as c (c.id)}
					<tr>
						<td
							><a href="/documents?correspondent_id={c.id}">{c.name}</a>
							{#if c.auto_created}<span
									class="badge"
									title={m.settings_auto_created_help()}
									>{m.settings_auto_created()}</span
								>{/if}</td
						>
						<td class="muted">{c.aliases.join(', ')}</td>
						<td>{c.document_count}</td>
						<td>
							<div class="row">
								<button class="secondary small" onclick={() => editCorrespondent(c)}>{m.common_edit()}</button>
								<button
									class="danger small"
									onclick={() =>
										remove(c.name, c.document_count, `/correspondents/${c.id}`, m.settings_correspondent_deleted())}
									>{m.common_delete()}</button
								>
							</div>
						</td>
					</tr>
				{:else}
					<tr><td colspan="4" class="muted">{m.settings_no_correspondent()}</td></tr>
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
		{m.settings_rules_intro()}
	</p>
	{#if ruleEdit}
		<form class="card" onsubmit={saveRule}>
			<div class="grid2">
				<label>{m.common_name()} <input bind:value={ruleEdit.name} required maxlength="100" /></label>
				<label
					>{m.settings_type()}
					<select bind:value={ruleEdit.kind}>
						{#each Object.entries(ruleKindLabels) as [k, l] (k)}<option value={k}>{l}</option>{/each}
					</select>
				</label>
			</div>
			<label
				>{ruleEdit.kind === 'keyword'
					? m.settings_pattern_keyword()
					: ruleEdit.kind === 'regex'
						? m.settings_pattern_regex()
						: m.settings_pattern_iban()}
				<input bind:value={ruleEdit.pattern} required maxlength="500" />
			</label>
			<div class="grid2">
				<label
					>{m.settings_suggested_category()}
					<select bind:value={ruleEdit.category_id}>
						<option value="">—</option>
						{#each catalog.categories as c (c.id)}<option value={c.id}>{c.name}</option>{/each}
					</select>
				</label>
				<label
					>{m.settings_suggested_correspondent()}
					<select bind:value={ruleEdit.correspondent_id}>
						<option value="">—</option>
						{#each catalog.correspondents as c (c.id)}<option value={c.id}>{c.name}</option>{/each}
					</select>
				</label>
			</div>
			<label
				>{m.settings_suggested_tags()}
				<select multiple bind:value={ruleEdit.tag_ids} size="5">
					{#each catalog.tags as t (t.id)}<option value={t.id}>{t.name}</option>{/each}
				</select>
			</label>
			<label
				>{m.settings_confidence_percent()}
				<input type="number" min="50" max="100" step="1" bind:value={ruleEdit.confidence} required />
				<span class="muted small">{m.settings_confidence_help()}</span>
			</label>
			<label class="inline"><input type="checkbox" bind:checked={ruleEdit.enabled} />{m.settings_rule_enabled()}</label>
			<div class="row">
				<button>{m.common_save()}</button>
				<button type="button" class="secondary" onclick={() => (ruleEdit = null)}>{m.common_cancel()}</button>
			</div>
		</form>
	{:else}
		<div class="row">
			<button onclick={() => editRule()}>{m.settings_rule_new()}</button>
			{#if session.user?.role === 'admin'}
				<button class="secondary" onclick={previewReapply}>{m.settings_reapply_preview()}</button>
			{/if}
		</div>
		{#if reapplyCount !== null}
			<div class="card info row">
				<span>{m.settings_reapply_summary({ n: reapplyCount })}</span>
				<button disabled={reapplyCount === 0} onclick={reapply}>{m.settings_reapply()}</button>
				<button class="secondary" onclick={() => (reapplyCount = null)}>{m.common_cancel()}</button>
			</div>
		{/if}
	{/if}
	<div class="card table-wrap">
		<table>
			<thead><tr><th>{m.common_name()}</th><th>{m.settings_condition()}</th><th>{m.settings_suggests()}</th><th>{m.settings_confidence()}</th><th></th></tr></thead>
			<tbody>
				{#each rules as r (r.id)}
					<tr class:disabled={!r.enabled}>
						<td>{r.enabled ? r.name : m.settings_rule_inactive({ name: r.name })}</td>
						<td><span class="muted">{m.settings_label_colon({ label: ruleKindLabels[r.kind] })}</span> <code>{r.pattern}</code></td>
						<td>{ruleTargets(r)}</td>
						<td>{m.settings_percent({ n: formatNumber(r.confidence) })}</td>
						<td>
							<div class="row">
								<button class="secondary small" onclick={() => editRule(r)}>{m.common_edit()}</button>
								<button class="danger small" onclick={() => removeRule(r)}>{m.common_delete()}</button>
							</div>
						</td>
					</tr>
				{:else}
					<tr><td colspan="5" class="muted">{m.settings_no_rule()}</td></tr>
				{/each}
			</tbody>
		</table>
	</div>
{:else}
	<p class="muted">
		<Rich text={m.settings_tags_intro()} />
	</p>
	{#if tagEdit}
		<form class="card" onsubmit={saveTag}>
			<div class="grid2">
				<label>{m.common_name()} <input bind:value={tagEdit.name} required maxlength="100" /></label>
				<div>
					<label class="inline"><input type="checkbox" bind:checked={tagEdit.useColor} />{m.settings_color()}</label>
					{#if tagEdit.useColor}<input type="color" bind:value={tagEdit.color} />{/if}
				</div>
			</div>
			<label class="inline"
				><input type="checkbox" bind:checked={tagEdit.technical} />{m.settings_tag_technical()}</label
			>
			<div class="row">
				<button>{m.common_save()}</button>
				<button type="button" class="secondary" onclick={() => (tagEdit = null)}>{m.common_cancel()}</button>
			</div>
			{#if tagEdit.id}
				<div class="row merge">
					<select bind:value={tagMerge} aria-label={m.settings_merge_into()}>
						<option value="">{m.settings_merge_into_option()}</option>
						{#each catalog.tags.filter((t) => t.id !== tagEdit?.id) as t (t.id)}
							<option value={t.id}>{t.name}</option>
						{/each}
					</select>
					<button type="button" class="secondary small" disabled={!tagMerge} onclick={mergeTag}
						>{m.settings_merge()}</button
					>
				</div>
			{/if}
		</form>
	{:else}
		<div class="row">
			<button onclick={() => editTag()}>{m.settings_tag_new()}</button>
			<input class="filter" type="search" placeholder={m.settings_filter()} bind:value={tagFilter} />
		</div>
	{/if}
	{#each tagGroups as [family, tags] (family)}
		<div class="card">
			<h2>{family || m.settings_no_family()}</h2>
			<div class="row">
				{#each tags as t (t.id)}
					<span class="tag" style:--tag={t.color}>
						<a href="/documents?tag_id={t.id}">{t.name}</a>
						<span class="muted">{t.document_count}</span>
						{#if t.technical}<span class="muted" title={m.settings_tag_technical_hint()}>⚙</span>{/if}
						<button aria-label={m.settings_edit_named({ name: t.name })} onclick={() => editTag(t)}>✎</button>
						<button
							aria-label={m.settings_delete_named({ name: t.name })}
							onclick={() => remove(t.name, t.document_count, `/tags/${t.id}`, m.settings_tag_deleted())}
							>×</button
						>
					</span>
				{/each}
			</div>
		</div>
	{:else}
		<p class="muted">{m.settings_no_tag()}</p>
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
