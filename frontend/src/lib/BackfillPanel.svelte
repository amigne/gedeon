<script lang="ts">
	// Reprise du fonds migré par l'IA (F-62) : aperçu, lancement, suivi, annulation (administrateurs).
	import { api, errorMessage, formatDate } from './api';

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
		gaps: number;
		batches: BatchRow[];
	}

	let current = $state<Backfill | null>(null);
	let preview = $state<Preview | null>(null);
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
	const dollars = (micros: number) => `${(micros / 1e6).toFixed(micros > 0 && micros < 10000 ? 4 : 2)} $`;
	const statusLabel: Record<Backfill['status'], string> = {
		running: 'en cours',
		paused: 'en pause',
		canceling: 'annulation en cours',
		canceled: 'annulée',
		done: 'terminée'
	};
	const batchLabel: Record<string, string> = {
		preparing: 'en préparation',
		submitted: 'chez le fournisseur',
		ended: 'terminé, résultats à relever',
		collected: 'relevé'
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
			preview = await api.post<Preview>('/ai/backfill/preview', body());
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
			preview = null;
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
	<h2>Reprise du fonds migré</h2>
	<p class="muted small">
		Documents importés de Mayan (étiquette <code>from:mayan</code>) ayant du texte. Les propositions ne modifient pas leur
		classement : un document dont la proposition diffère est marqué « écart IA » et se revoit depuis la liste (filtre
		« Écart avec l’IA »), champ par champ. Lots de 100 documents, traités en général en moins d’une heure, au plus en
		24 heures.
	</p>
	{#if error}<p class="error">{error}</p>{/if}

	{#if current}
		<p>
			<strong>Dernière reprise : {statusLabel[current.status]}</strong> (lancée le {formatDate(current.created_at)}).
			{current.progress.done ?? 0} proposition(s) sur {current.total} document(s) ;
			{current.progress.pending ?? 0} en attente, {current.progress.submitted ?? 0} chez le fournisseur,
			{current.progress.failed ?? 0} en échec{current.progress.skipped ? `, ${current.progress.skipped} ignoré(s)` : ''}.
			Écarts trouvés : {current.gaps}. Coût : {dollars(current.cost_micros)}.
		</p>
		<progress max={current.total || 1} value={(current.progress.done ?? 0) + (current.progress.failed ?? 0)}></progress>
		{#if current.message}<p class="card warning">{current.message}</p>{/if}
		{#if active}
			<div class="row">
				{#if current.status === 'paused'}
					<button disabled={busy} onclick={() => act('/ai/backfill/resume')}>Reprendre</button>
				{/if}
				{#if current.status !== 'canceling'}
					<button class="secondary" disabled={busy} onclick={() => act('/ai/backfill/cancel')}>Annuler la reprise</button>
				{/if}
				<a href="/documents?ai_gap=true">Voir les écarts</a>
				{#if current.progress.failed}<a href="/documents?ai_failed=true">Voir les échecs</a>{/if}
			</div>
		{:else if current.gaps > 0 || current.progress.failed}
			<p class="row">
				{#if current.gaps > 0}<a href="/documents?ai_gap=true">Voir les documents avec un écart</a>{/if}
				{#if current.progress.failed}<a href="/documents?ai_failed=true"
						>Voir les {current.progress.failed} échec(s), à classer à la main</a
					>{/if}
			</p>
		{/if}
		{#if current.batches.length}
			<details>
				<summary>Lots ({current.batches.length})</summary>
				<ul>
					{#each current.batches as b (b.id)}
						<li>
							{formatDate(b.created_at)} : {b.requests} requête(s), {batchLabel[b.status] ?? b.status}
							{#if b.counts}({b.counts.succeeded ?? 0} réussie(s), {b.counts.errored ?? 0} en erreur, {b.counts
									.expired ?? 0} expirée(s)){/if}
							{#if b.status === 'collected'}, {dollars(b.cost_micros)}{/if}
						</li>
					{/each}
				</ul>
			</details>
		{/if}
	{/if}

	{#if !active}
		<h3>Nouvelle reprise</h3>
		<div class="grid2">
			<label class="inline"><input type="checkbox" bind:checked={filters.without_category} /> Sans catégorie seulement</label>
			<label class="inline"
				><input type="checkbox" bind:checked={filters.without_correspondent} /> Sans correspondant seulement</label
			>
			<label>Date du document à partir du <input type="date" bind:value={filters.date_from} /></label>
			<label>jusqu’au <input type="date" bind:value={filters.date_to} /></label>
		</div>
		<label class="inline"
			><input type="checkbox" bind:checked={filters.include_proposed} /> Reprendre aussi les documents déjà proposés</label
		>
		<div class="row">
			<button class="secondary" disabled={busy} onclick={estimate}>Estimer</button>
		</div>
		{#if preview}
			<p>
				{preview.documents} document(s), {preview.batches} lot(s), avec {preview.provider} ({preview.model}). Coût probable :
				{dollars(preview.estimated_cost_micros)} ; au plus {dollars(preview.max_cost_micros)} (tarif des lots, moitié prix).
				Le coût maximal de chaque lot est réservé sur le plafond mensuel ; s’il ne le permet pas, la reprise se met en pause.
			</p>
			<button disabled={busy || preview.documents === 0} onclick={() => act('/ai/backfill', body())}
				>Lancer la reprise</button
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
