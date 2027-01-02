<script lang="ts">
	// Reproposer par lots (F-62, F-64) : aperçu, lancement, suivi, annulation (administrateurs).
	import { api, errorMessage } from './api';
	import { formatDate, formatDollars, m } from './i18n';
	import Rich from './Rich.svelte';

	let { onchange }: { onchange?: () => void } = $props();

	interface Filters {
		without_category: boolean;
		without_correspondent: boolean;
		date_from?: string | null;
		date_to?: string | null;
		include_proposed: boolean;
	}
	interface Preview {
		documents: number;
		estimated_cost_micros: number;
		max_cost_micros: number;
		batches: number;
		provider: string;
		model: string;
	}
	interface BatchRow {
		id: string;
		created_at: string;
		status: string;
		requests: number;
		counts: Record<string, number> | null;
		cost_micros: number;
		ended_at: string | null;
	}
	interface Backfill {
		id: string;
		created_at: string;
		status: 'running' | 'paused' | 'canceling' | 'canceled' | 'done';
		message: string | null;
		total: number;
		finished_at: string | null;
		progress: Record<string, number>;
		cost_micros: number;
		batches: BatchRow[];
	}

	let current = $state<Backfill | null>(null);
	/** Estimate, with the filters it was made for. */
	let estimated = $state<{ filters: string; preview: Preview } | null>(null);
	let filters = $state({
		without_category: false,
		without_correspondent: false,
		date_from: '',
		date_to: '',
		include_proposed: false
	});
	let error = $state('');
	let busy = $state(false);

	const active = $derived(current && ['running', 'paused', 'canceling'].includes(current.status));
	const statusLabel: Record<Backfill['status'], string> = {
		running: m.backfill_status_running(),
		paused: m.backfill_status_paused(),
		canceling: m.backfill_status_canceling(),
		canceled: m.backfill_status_canceled(),
		done: m.backfill_status_done()
	};
	const batchLabel: Record<string, string> = {
		preparing: m.backfill_batch_preparing(),
		submitted: m.backfill_batch_submitted(),
		ended: m.backfill_batch_ended(),
		collected: m.backfill_batch_collected()
	};

	function body(): { filters: Filters } {
		return {
			filters: {
				without_category: filters.without_category,
				without_correspondent: filters.without_correspondent,
				date_from: filters.date_from || null,
				date_to: filters.date_to || null,
				include_proposed: filters.include_proposed
			}
		};
	}

	const keyOf = (b: ReturnType<typeof body>) => JSON.stringify(b);
	// What is sent is what was announced: an estimate only counts for its own filters (#342).
	const preview = $derived(estimated?.filters === keyOf(body()) ? estimated.preview : null);

	async function load() {
		try {
			current = await api.get<Backfill | null>('/ai/backfill');
		} catch (e) {
			error = errorMessage(e);
		}
	}

	$effect(() => {
		load();
		const t = setInterval(() => {
			if (active) load();
		}, 15000);
		return () => clearInterval(t);
	});

	async function estimate() {
		error = '';
		busy = true;
		try {
			const sent = body();
			const preview = await api.post<Preview>('/ai/backfill/preview', sent);
			estimated = { filters: keyOf(sent), preview };
		} catch (e) {
			error = errorMessage(e);
		} finally {
			busy = false;
		}
	}

	async function act(path: string, payload: unknown = {}) {
		error = '';
		busy = true;
		try {
			await api.post(path, payload);
			estimated = null;
			await load();
			onchange?.();
		} catch (e) {
			error = errorMessage(e);
		} finally {
			busy = false;
		}
	}
</script>

<div class="card">
	<h2>{m.backfill_heading()}</h2>
	<p class="muted small">
		{m.backfill_intro()}
	</p>
	{#if error}<p class="error">{error}</p>{/if}

	{#if current}
		<p>
			<Rich
				text={m.backfill_last_run({
					status: statusLabel[current.status],
					date: formatDate(current.created_at)
				})}
			/>
			{(current.progress.skipped ? m.backfill_progress_skipped : m.backfill_progress)({
				done: current.progress.done ?? 0,
				total: current.total,
				pending: current.progress.pending ?? 0,
				submitted: current.progress.submitted ?? 0,
				failed: current.progress.failed ?? 0,
				skipped: current.progress.skipped ?? 0
			})}
			{m.backfill_cost({ cost: formatDollars(current.cost_micros) })}
		</p>
		<progress max={current.total || 1} value={(current.progress.done ?? 0) + (current.progress.failed ?? 0)}></progress>
		{#if current.message}<p class="card warning">{current.message}</p>{/if}
		{#if active}
			<div class="row">
				{#if current.status === 'paused'}
					<button disabled={busy} onclick={() => act('/ai/backfill/resume')}>{m.backfill_resume()}</button>
				{/if}
				{#if current.status !== 'canceling'}
					<button class="secondary" disabled={busy} onclick={() => act('/ai/backfill/cancel')}>{m.backfill_cancel()}</button
					>
				{/if}
				{#if current.progress.failed}<a href="/documents?ai_failed=true">{m.backfill_see_failures()}</a>{/if}
			</div>
		{:else if current.progress.failed}
			<p class="row">
				<a href="/documents?ai_failed=true">{m.backfill_see_failures_manual({ count: current.progress.failed })}</a
				>
			</p>
		{/if}
		{#if current.batches.length}
			<details>
				<summary>{m.backfill_batches({ count: current.batches.length })}</summary>
				<ul>
					{#each current.batches as b (b.id)}
						<li>
							{m.backfill_batch_line({
								date: formatDate(b.created_at),
								count: b.requests,
								status: batchLabel[b.status] ?? b.status
							})}
							{#if b.counts}{m.backfill_batch_counts({
									succeeded: b.counts.succeeded ?? 0,
									errored: b.counts.errored ?? 0,
									expired: b.counts.expired ?? 0
								})}{/if}
							{#if b.status === 'collected'}, {formatDollars(b.cost_micros)}{/if}
						</li>
					{/each}
				</ul>
			</details>
		{/if}
	{/if}

	{#if !active}
		<h3>{m.backfill_new_run()}</h3>
		<div class="grid2">
			<label class="inline"><input type="checkbox" bind:checked={filters.without_category} /> {m.backfill_without_category()}</label>
			<label class="inline"
				><input type="checkbox" bind:checked={filters.without_correspondent} /> {m.backfill_without_correspondent()}</label
			>
			<label>{m.backfill_date_from()} <input type="date" bind:value={filters.date_from} /></label>
			<label>{m.backfill_date_to()} <input type="date" bind:value={filters.date_to} /></label>
		</div>
		<label class="inline"
			><input type="checkbox" bind:checked={filters.include_proposed} /> {m.backfill_include_proposed()}</label
		>
		<div class="row">
			<button class="secondary" disabled={busy} onclick={estimate}>{m.backfill_estimate()}</button>
		</div>
		{#if preview}
			<p>
				{m.backfill_preview({
					documents: preview.documents,
					batches: preview.batches,
					provider: preview.provider,
					model: preview.model
				})}
				{m.backfill_preview_cost({
					estimated: formatDollars(preview.estimated_cost_micros),
					maximum: formatDollars(preview.max_cost_micros)
				})}
				{m.backfill_preview_limit()}
			</p>
			<button disabled={busy || preview.documents === 0} onclick={() => act('/ai/backfill', body())}
				>{m.backfill_start()}</button
			>
		{/if}
	{/if}
</div>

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
	.warning {
		border-left: 4px solid var(--warning, #c80);
	}
	progress {
		width: 100%;
	}
</style>
