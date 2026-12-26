<script lang="ts">
	// Classement automatique (F-64) : auto-confirmation, niveaux de l'IA, échantillon
	// « à contrôler », taux d'erreur mesurés et garde-fou (administrateurs).
	import { api, errorMessage } from './api';
	import { catalog } from './catalog.svelte';
	import { ask } from './dialog.svelte';
	import { formatDate, formatNumber, m } from './i18n';
	import Rich from './Rich.svelte';

	interface Settings {
		auto_confirm: boolean;
		threshold: number;
		gap: number;
		ai_high: number;
		ai_medium: number;
		ai_low: number;
		sample_full: number;
		sample_mid_until: number;
		sample_mid_rate: number;
		sample_rate: number;
		guard_errors: number;
		sampling_since: string;
		suspended_at: string | null;
		conf_arrival: number;
		conf_qr: number;
		conf_import: number;
		conf_text: number;
	}
	interface Rate {
		key: string;
		field_id: string | null;
		checks: number;
		errors: number;
		/** Valeurs laissées vides puis remplies (hors erreurs). */
		missing: number;
	}
	interface Stats {
		drawn: number;
		rate: number;
		checks: number;
		errors: number;
		recent_checks: number;
		recent_errors: number;
		recent_by_field: Rate[];
		held: boolean;
		needed: number;
		checked_since: number;
		decisive: string[];
		guard_min: number;
		by_field: Rate[];
		by_level: Rate[];
		pending: number;
		sampling_since: string;
		suspended_at: string | null;
		suspended_reason: { field: string; checks: number; errors: number; threshold: number } | null;
	}

	/** Titre automatique d'après un modèle (issue #91). */
	interface TitleSettings {
		template: string;
		date_format: string;
		suggested: string;
		eligible: number;
	}

	let data = $state<Settings | null>(null);
	let title = $state<TitleSettings | null>(null);
	let titleForm = $state({ template: '', date_format: '' });
	let titleError = $state('');
	let titleNotice = $state('');
	let form = $state<Omit<Settings, 'sampling_since' | 'suspended_at'> | null>(null);
	let stats = $state<Stats | null>(null);
	let error = $state('');
	let notice = $state('');
	let busy = $state(false);

	function fill(s: Settings) {
		data = s;
		const { sampling_since: _since, suspended_at: _suspended, ...rest } = s;
		form = { ...rest };
	}

	async function loadStats() {
		try {
			stats = await api.get<Stats>('/settings/classification/stats');
		} catch (e) {
			error = errorMessage(e);
		}
	}

	$effect(() => {
		api
			.get<Settings>('/settings/classification')
			.then(fill)
			.catch((e) => (error = errorMessage(e)));
		loadStats();
		api
			.get<TitleSettings>('/settings/title')
			.then(fillTitle)
			.catch((e) => (titleError = errorMessage(e)));
		catalog.load();
	});

	function fillTitle(t: TitleSettings) {
		title = t;
		titleForm = { template: t.template, date_format: t.date_format };
	}

	async function saveTitle(e: SubmitEvent) {
		e.preventDefault();
		titleError = '';
		titleNotice = '';
		busy = true;
		try {
			fillTitle(await api.put<TitleSettings>('/settings/title', titleForm));
			titleNotice = titleForm.template ? m.classif_template_saved() : m.classif_auto_title_disabled();
		} catch (e) {
			titleError = errorMessage(e);
		} finally {
			busy = false;
		}
	}

	async function applyTitle() {
		if (!title) return;
		const ok = await ask({
			title: m.classif_apply_title(),
			message: m.classif_apply_message({ n: title.eligible }),
			confirmLabel: m.classif_apply()
		});
		if (!ok) return;
		titleError = '';
		try {
			const r = await api.post<{ queued: number }>('/settings/title/apply', {});
			titleNotice = m.classif_queued({ n: r.queued });
		} catch (e) {
			titleError = errorMessage(e);
		}
	}

	async function save(e: SubmitEvent) {
		e.preventDefault();
		if (!form) return;
		error = '';
		notice = '';
		busy = true;
		try {
			const body = Object.fromEntries(
				Object.entries(form).map(([k, v]) => [k, typeof v === 'boolean' ? v : Number(v)])
			);
			fill(await api.put<Settings>('/settings/classification', body));
			notice = m.classif_settings_saved();
			loadStats();
		} catch (e) {
			error = errorMessage(e);
		} finally {
			busy = false;
		}
	}

	async function resume() {
		const ok = await ask({
			title: m.classif_resume_title(),
			message: m.classif_resume_message(),
			confirmLabel: m.classif_resume()
		});
		if (!ok) return;
		error = '';
		try {
			// Only the suspension changes: the settings being edited stay in the form.
			data = await api.post<Settings>('/settings/classification/resume', {});
			notice = m.classif_resumed();
			loadStats();
		} catch (e) {
			error = errorMessage(e);
		}
	}

	const FIELDS: Record<string, string> = {
		category: m.common_category(),
		correspondent: m.common_correspondent(),
		date: m.common_date(),
		tags: m.common_tags()
	};
	const LEVELS: Record<string, string> = {
		high: m.classif_level_high(),
		medium: m.classif_level_medium(),
		low: m.classif_level_low()
	};
	const fieldLabel = (r: Rate) =>
		r.key === 'custom' ? (r.field_id && catalog.field(r.field_id)?.name) || m.classif_deleted_field() : FIELDS[r.key] || r.key;
	const pct = (errors: number, checks: number) =>
		checks
			? m.classif_percent({ value: formatNumber((100 * errors) / checks, { maximumFractionDigits: 1 }) })
			: '—';
	let tier = $derived.by(() => {
		if (!stats || !data) return '';
		if (stats.drawn < data.sample_full) return m.classif_tier_all({ drawn: stats.drawn, total: data.sample_full });
		if (stats.drawn < data.sample_mid_until)
			return m.classif_tier_mid({
				rate: data.sample_mid_rate,
				drawn: stats.drawn,
				total: data.sample_mid_until
			});
		return m.classif_tier_permanent({ rate: data.sample_rate });
	});
</script>

<p class="muted">{m.classif_intro()}</p>
{#if error}<p class="error">{error}</p>{/if}
{#if notice}<p class="success">{notice}</p>{/if}

{#if data?.suspended_at}
	<div class="card warning">
		<p>
			<Rich text={m.classif_suspended_since({ date: formatDate(data.suspended_at) })} />
			{#if stats?.suspended_reason}
				{@const r = stats.suspended_reason}
				{m.classif_suspended_reason({
					errors: r.errors,
					checks: r.checks,
					field: FIELDS[r.field] ?? r.field,
					rate: pct(r.errors, r.checks),
					threshold: r.threshold
				})}
			{:else}
				{m.classif_suspended_too_many()}
			{/if}
			{m.classif_suspended_effect()}
		</p>
		<button type="button" onclick={resume}>{m.classif_resume_auto()}</button>
	</div>
{/if}

{#if stats?.held && !data?.suspended_at}
	<div class="card warning">
		<p>
			<Rich text={m.classif_held({ done: stats.checked_since, needed: stats.needed })} />
		</p>
		<a href="/documents?status=sample">{m.classif_documents_to_check()}</a>
	</div>
{/if}

{#if form}
	<form class="card" onsubmit={save}>
		<h2>{m.classif_auto_confirm_heading()}</h2>
		<label class="inline"
			><input type="checkbox" bind:checked={form.auto_confirm} /> {m.classif_auto_confirm_label()}</label
		>
		<div class="grid2">
			<label
				>{m.classif_threshold()}
				<input type="number" min="50" max="100" bind:value={form.threshold} required />
			</label>
			<label
				>{m.classif_gap()}
				<input type="number" min="0" max="100" bind:value={form.gap} required />
			</label>
		</div>
		<h2>{m.classif_confidences_heading()}</h2>
		<div class="grid3">
			<label
				>{m.classif_conf_arrival()}
				<input type="number" min="0" max="100" bind:value={form.conf_arrival} required />
			</label>
			<label>{m.classif_conf_qr()} <input type="number" min="0" max="100" bind:value={form.conf_qr} required /></label>
			<label
				>{m.classif_conf_import()}
				<input type="number" min="0" max="100" bind:value={form.conf_import} required />
			</label>
			<label
				>{m.classif_conf_text()}
				<input type="number" min="0" max="100" bind:value={form.conf_text} required />
			</label>
		</div>
		<p class="muted small">
			{m.classif_confidences_help()}
		</p>
		<h2>{m.classif_ai_levels_heading()}</h2>
		<div class="grid3">
			<label>{m.classif_ai_high()} <input type="number" min="0" max="100" bind:value={form.ai_high} required /></label>
			<label>{m.classif_ai_medium()} <input type="number" min="0" max="100" bind:value={form.ai_medium} required /></label>
			<label>{m.classif_ai_low()} <input type="number" min="0" max="100" bind:value={form.ai_low} required /></label>
		</div>
		<h2>{m.classif_sample_heading()}</h2>
		<div class="grid3">
			<label
				>{m.classif_sample_full()}
				<input type="number" min="0" bind:value={form.sample_full} required />
			</label>
			<label
				>{m.classif_sample_mid_rate()}
				<input type="number" min="0" max="100" bind:value={form.sample_mid_rate} required />
			</label>
			<label
				>{m.classif_sample_mid_until()}
				<input type="number" min="0" bind:value={form.sample_mid_until} required />
			</label>
		</div>
		<div class="grid3">
			<label
				>{m.classif_sample_rate()}
				<input type="number" min="0" max="100" bind:value={form.sample_rate} required />
			</label>
			<label
				>{m.classif_guard_errors()}
				<input type="number" min="0" max="100" bind:value={form.guard_errors} required />
			</label>
		</div>
		<p class="muted small">
			{m.classif_guard_help()}
		</p>
		<button disabled={busy}>{m.common_save()}</button>
	</form>
{/if}

{#if title}
	<form class="card" onsubmit={saveTitle}>
		<h2>{m.classif_title_heading()}</h2>
		{#if titleError}<p class="error">{titleError}</p>{/if}
		{#if titleNotice}<p class="success">{titleNotice}</p>{/if}
		<p class="muted small">
			<Rich text={m.classif_title_help()} />
		</p>
		<div class="grid2">
			<label
				>{m.classif_template()}
				<input bind:value={titleForm.template} maxlength="200" placeholder={title.suggested} />
			</label>
			<label
				>{m.classif_date_format()}
				<input bind:value={titleForm.date_format} maxlength="50" placeholder={'JJ.MM.AAAA' /* texte-ok : codes de format du serveur */} />
			</label>
		</div>
		<p class="muted small"><Rich text={m.classif_date_format_help()} /></p>
		<div class="row">
			<button disabled={busy}>{m.classif_save_template()}</button>
			{#if !titleForm.template}
				<button type="button" class="secondary" onclick={() => (titleForm.template = title?.suggested ?? '')}
					>{m.classif_suggest_template()}</button
				>
			{/if}
			{#if title.template}
				<button type="button" class="secondary" disabled={busy || !title.eligible} onclick={applyTitle}
					>{m.classif_apply_existing({ count: title.eligible })}</button
				>
			{/if}
		</div>
	</form>
{/if}

{#if stats}
	<div class="card table-wrap">
		<h2>{m.classif_measures_heading()}</h2>
		<p>
			{m.classif_current_tier({ tier })}
			{m.classif_checks_total({
				checks: stats.checks,
				errors: stats.errors,
				rate: pct(stats.errors, stats.checks)
			})}
			{m.classif_checks_recent({
				date: formatDate(stats.sampling_since),
				checks: stats.recent_checks,
				rate: pct(stats.recent_errors, stats.recent_checks)
			})}
			{m.classif_pending({ n: stats.pending })}
		</p>
		{#if stats.recent_by_field.length}
			<h3>{m.classif_guard_heading()}</h3>
			<table>
				<thead>
					<tr>
						<th>{m.common_custom_field()}</th>
						<th class="num">{m.classif_checks()}</th>
						<th class="num">{m.classif_errors()}</th>
						<th class="num">{m.classif_missing()}</th>
						<th class="num">{m.classif_rate()}</th>
					</tr>
				</thead>
				<tbody>
					{#each stats.recent_by_field as r (r.key + (r.field_id ?? ''))}
						<tr>
							<td
								>{fieldLabel(r)}{#if stats.decisive.includes(r.key)}
									<span class="muted small"
										>{r.checks < stats.guard_min
											? m.classif_decisive_minimum({ checks: r.checks, min: stats.guard_min })
											: m.classif_decisive()}</span
									>{/if}</td
							>
							<td class="num">{r.checks}</td>
							<td class="num">{r.errors}</td>
							<td class="num">{r.missing}</td>
							<td class="num">{pct(r.errors, r.checks)}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		{/if}
		{#if stats.by_field.length}
			<h3>{m.classif_all_time()}</h3>
			<table>
				<thead>
					<tr>
						<th>{m.common_custom_field()}</th>
						<th class="num">{m.classif_checks()}</th>
						<th class="num">{m.classif_errors()}</th>
						<th class="num">{m.classif_missing()}</th>
						<th class="num">{m.classif_rate()}</th>
					</tr>
				</thead>
				<tbody>
					{#each stats.by_field as r (r.key + (r.field_id ?? ''))}
						<tr>
							<td>{fieldLabel(r)}</td>
							<td class="num">{r.checks}</td>
							<td class="num">{r.errors}</td>
							<td class="num">{r.missing}</td>
							<td class="num">{pct(r.errors, r.checks)}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		{/if}
		{#if stats.by_level.length}
			<table>
				<thead>
					<tr>
						<th>{m.classif_ai_level()}</th>
						<th class="num">{m.classif_values()}</th>
						<th class="num">{m.classif_errors()}</th>
						<th class="num">{m.classif_rate()}</th>
					</tr>
				</thead>
				<tbody>
					{#each stats.by_level as r (r.key)}
						<tr>
							<td>{LEVELS[r.key] ?? r.key}</td>
							<td class="num">{r.checks}</td>
							<td class="num">{r.errors}</td>
							<td class="num">{pct(r.errors, r.checks)}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		{/if}
		{#if !stats.checks}<p class="muted">{m.classif_no_checks()}</p>{/if}
	</div>
{/if}

<style>
	.small {
		font-size: 0.85rem;
	}
	.inline {
		display: inline-flex;
		align-items: center;
		gap: 0.4rem;
		font-weight: normal;
	}
	.num {
		text-align: right;
		white-space: nowrap;
	}
	.warning {
		border-left: 4px solid var(--warning, #c80);
	}
	.grid3 {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(12rem, 1fr));
		gap: 0 1rem;
	}
</style>
