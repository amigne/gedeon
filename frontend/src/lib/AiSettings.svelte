<script lang="ts">
	// Classification par l'IA (F-60) : fournisseur, clé, plafonds, test et consommation (administrateurs).
	import { api, errorMessage } from './api';
	import { ask } from './dialog.svelte';
	import { formatDate, formatDollars, formatNumber, m, region } from './i18n';
	import Rich from './Rich.svelte';
	import BackfillPanel from './BackfillPanel.svelte';

	type Provider = 'anthropic' | 'mistral' | 'openai' | 'openai_compatible';
	interface Model {
		id: string;
		label: string;
		input: number;
		output: number;
	}
	interface Settings {
		enabled: boolean;
		provider: Provider;
		model: string;
		has_key: boolean;
		monthly_budget_cents: number;
		max_chars: number;
		instructions: string;
		updated_at: string | null;
		reread_enabled: boolean;
		backfill_enabled: boolean;
		providers: { id: Provider; label: string; available: boolean }[];
		models: Model[];
		effort: string;
		max_tokens: number;
	}
	interface MonthUsage {
		month: string;
		calls: number;
		failures: number;
		input_tokens: number;
		output_tokens: number;
		cache_write_tokens: number;
		cache_read_tokens: number;
		cost_micros: number;
		capped_at: string | null;
		reset_micros: number;
		reset_at: string | null;
	}
	interface Usage {
		month: string;
		budget_micros: number;
		spent_micros: number;
		capped: boolean;
		months: MonthUsage[];
	}

	let data = $state<Settings | null>(null);
	let usage = $state<Usage | null>(null);
	let form = $state({
		enabled: false,
		provider: 'anthropic' as Provider,
		model: '',
		api_key: '',
		clear_key: false,
		budget: '5.00',
		max_chars: 12000,
		instructions: '',
		reread_enabled: false,
		backfill_enabled: false
	});
	let error = $state('');
	let notice = $state('');
	let busy = $state(false);

	function fill(s: Settings) {
		data = s;
		form = {
			enabled: s.enabled,
			provider: s.provider,
			model: s.model,
			api_key: '',
			clear_key: false,
			budget: (s.monthly_budget_cents / 100).toFixed(2),
			max_chars: s.max_chars,
			instructions: s.instructions,
			reread_enabled: s.reread_enabled,
			backfill_enabled: s.backfill_enabled
		};
	}

	async function loadUsage() {
		try {
			usage = await api.get<Usage>('/settings/ai/usage');
		} catch (e) {
			error = errorMessage(e);
		}
	}

	$effect(() => {
		api
			.get<Settings>('/settings/ai')
			.then(fill)
			.catch((e) => (error = errorMessage(e)));
		loadUsage();
	});

	/** Tarif d'un modèle, en dollars, sans décimales superflues. */
	const price = (v: number) =>
		formatNumber(v, {
			style: 'currency',
			currency: 'USD',
			currencyDisplay: 'narrowSymbol',
			minimumFractionDigits: 0,
			maximumFractionDigits: 4
		});
	const monthLabel = (month: string) => {
		const [y, mo] = month.split('-').map(Number);
		return new Date(y, mo - 1, 1).toLocaleDateString(region, { month: 'long', year: 'numeric' });
	};
	let model = $derived(data?.models.find((x) => x.id === form.model));
	// Ordre de grandeur pour un document de la taille maximale (environ 3,5 caractères par token).
	let perDoc = $derived(
		model ? ((form.max_chars / 3.5 + 3000) * model.input + 600 * model.output) / 1e6 : 0
	);

	async function save(e: SubmitEvent) {
		e.preventDefault();
		error = '';
		notice = '';
		const cents = Math.round(Number(form.budget.replace(',', '.')) * 100);
		if (!Number.isFinite(cents) || cents < 0) {
			error = m.ai_settings_invalid_budget();
			return;
		}
		busy = true;
		try {
			const body: Record<string, unknown> = {
				enabled: form.enabled,
				provider: form.provider,
				model: form.model,
				monthly_budget_cents: cents,
				max_chars: Number(form.max_chars),
				instructions: form.instructions,
				reread_enabled: form.reread_enabled,
				backfill_enabled: form.backfill_enabled
			};
			if (form.api_key.trim()) body.api_key = form.api_key.trim();
			if (form.clear_key) body.clear_key = true;
			fill(await api.put<Settings>('/settings/ai', body));
			notice = m.ai_settings_saved();
			loadUsage();
		} catch (e) {
			error = errorMessage(e);
		} finally {
			busy = false;
		}
	}

	/** Remise à zéro du compteur du mois : la dépense réelle reste dans l'historique. */
	async function resetMonth() {
		const ok = await ask({
			title: m.ai_settings_reset_title(),
			message: m.ai_settings_reset_message(),
			confirmLabel: m.ai_settings_reset()
		});
		if (!ok) return;
		error = '';
		notice = '';
		try {
			usage = await api.post<Usage>('/settings/ai/usage/reset', {});
			notice = m.ai_settings_reset_done();
		} catch (e) {
			error = errorMessage(e);
		}
	}

	async function test() {
		error = '';
		notice = '';
		busy = true;
		try {
			await api.post('/settings/ai/test', {});
			notice = m.ai_settings_test_ok();
		} catch (e) {
			error = errorMessage(e);
		} finally {
			busy = false;
		}
	}
</script>

<p class="muted">{m.ai_settings_intro()}</p>
{#if error}<p class="error">{error}</p>{/if}
{#if notice}<p class="success">{notice}</p>{/if}

{#if usage?.capped}
	<p class="card warning">
		<Rich text={m.ai_settings_capped()} />
	</p>
{/if}

{#if data}
	<form class="card" onsubmit={save}>
		<h2>{m.ai_settings_provider()}</h2>
		<label class="inline"
			><input type="checkbox" bind:checked={form.enabled} /> {m.ai_settings_enable()}</label
		>
		<div class="grid2">
			<label
				>{m.ai_settings_provider()}
				<select bind:value={form.provider}>
					{#each data.providers as p (p.id)}
						<option value={p.id} disabled={!p.available}>{p.available ? p.label : m.ai_settings_provider_soon({ name: p.label })}</option>
					{/each}
				</select>
			</label>
			<label
				>{m.ai_settings_model()}
				<select bind:value={form.model}>
					{#each data.models as x (x.id)}
						<option value={x.id}
							>{m.ai_settings_model_option({
								label: x.label,
								input: price(x.input),
								output: price(x.output)
							})}</option
						>
					{/each}
				</select>
			</label>
		</div>
		<label
			>{data.has_key ? m.ai_settings_key_keep() : m.ai_settings_key()}
			<input
				type="password"
				bind:value={form.api_key}
				maxlength="500"
				autocomplete="off"
				disabled={form.clear_key}
				placeholder={data.has_key ? '••••••••' : 'sk-ant-…' /* texte-ok : forme d'une clé */}
			/>
		</label>
		{#if data.has_key}
			<label class="inline"><input type="checkbox" bind:checked={form.clear_key} /> {m.ai_settings_key_clear()}</label>
		{/if}
		<div class="grid2">
			<label
				>{m.ai_settings_budget()}
				<input bind:value={form.budget} inputmode="decimal" required />
			</label>
			<label
				>{m.ai_settings_max_chars()}
				<input type="number" min="1000" max="100000" step="1000" bind:value={form.max_chars} required />
			</label>
		</div>
		<p class="muted small">
			{m.ai_settings_cost_help({ cost: formatDollars(perDoc * 1e6, 4) })}
		</p>
		<label
			>{m.ai_settings_instructions()}
			<textarea
				bind:value={form.instructions}
				maxlength="500"
				rows="3"
				placeholder={m.ai_settings_instructions_placeholder()}
			></textarea>
		</label>
		<h2>{m.ai_settings_other_uses()}</h2>
		<label class="inline"
			><input type="checkbox" bind:checked={form.reread_enabled} /> {m.ai_settings_reread_label()}</label
		>
		<p class="muted small">
			<Rich text={m.ai_settings_reread_help()} />
		</p>
		<label class="inline"
			><input type="checkbox" bind:checked={form.backfill_enabled} /> {m.ai_settings_backfill_label()}</label
		>
		<p class="muted small">
			{m.ai_settings_backfill_help()}
		</p>
		<p class="muted small">
			{m.ai_settings_data_help({ effort: data.effort, tokens: formatNumber(data.max_tokens) })}
			{#if data.updated_at}{m.ai_settings_last_change({ date: formatDate(data.updated_at) })}{/if}
		</p>
		<div class="row">
			<button disabled={busy}>{m.common_save()}</button>
			<button type="button" class="secondary" disabled={busy || !data.has_key} onclick={test}
				>{m.ai_settings_test()}</button
			>
		</div>
	</form>

	{#if data.backfill_enabled && data.has_key}
		<BackfillPanel onchange={loadUsage} />
	{/if}

	<div class="card table-wrap">
		<h2>{m.ai_settings_usage_heading()}</h2>
		{#if usage}
			<p>
				{m.ai_settings_this_month({
					spent: formatDollars(usage.spent_micros),
					budget: formatDollars(usage.budget_micros)
				})}
				<progress max={usage.budget_micros || 1} value={Math.min(usage.spent_micros, usage.budget_micros)}></progress>
				<button type="button" class="secondary small" onclick={resetMonth}>{m.ai_settings_reset_counter()}</button
				>
			</p>
			{#if usage.months[0]?.month === usage.month && usage.months[0].reset_at}
				<p class="muted small">
					{m.ai_settings_reset_info({
						date: formatDate(usage.months[0].reset_at),
						amount: formatDollars(usage.months[0].reset_micros)
					})}
				</p>
			{/if}
			{#if usage.months.length}
				<table>
					<thead>
						<tr>
							<th>{m.ai_settings_month()}</th>
							<th class="num">{m.ai_settings_calls()}</th>
							<th class="num">{m.ai_settings_failures()}</th>
							<th class="num">{m.ai_settings_input_tokens()}</th>
							<th class="num">{m.ai_settings_cache_tokens()}</th>
							<th class="num">{m.ai_settings_output_tokens()}</th>
							<th class="num">{m.ai_settings_estimated_cost()}</th>
						</tr>
					</thead>
					<tbody>
						{#each usage.months as u (u.month)}
							<tr>
								<td>{u.capped_at
										? m.ai_settings_month_capped({ month: monthLabel(u.month) })
										: monthLabel(u.month)}</td>
								<td class="num">{formatNumber(u.calls)}</td>
								<td class="num">{formatNumber(u.failures)}</td>
								<td class="num">{formatNumber(u.input_tokens + u.cache_write_tokens + u.cache_read_tokens)}</td>
								<td class="num">{formatNumber(u.cache_write_tokens)} / {formatNumber(u.cache_read_tokens)}</td>
								<td class="num">{formatNumber(u.output_tokens)}</td>
								<td class="num">{formatDollars(u.cost_micros)}</td>
							</tr>
						{/each}
					</tbody>
				</table>
				<p class="muted small">
					{m.ai_settings_cost_note()}
				</p>
			{:else}
				<p class="muted">{m.ai_settings_no_calls()}</p>
			{/if}
		{/if}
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
	textarea {
		width: 100%;
	}
</style>
