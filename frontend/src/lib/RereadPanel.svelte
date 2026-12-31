<script lang="ts">
	// Relecture des pages par l'IA (F-63) : qualité de lecture, choix des pages, aperçu de ce qui part,
	// validation du texte relu et retour au texte de Tesseract.
	import {
		api,
		errorMessage,
		DOUBTFUL_BELOW,
		type AiStatus,
		type RereadPreview,
		type RereadState
	} from './api';
	import { formatDollars, formatNumber, formatSize, m } from './i18n';
	import FoldCard from './FoldCard.svelte';
	import Rich from './Rich.svelte';

	let {
		documentId,
		canWrite,
		ai,
		fold,
		version,
		onchanged
	}: {
		documentId: string;
		canWrite: boolean;
		ai: AiStatus | null;
		/** Folded behind its heading, unless it shows an error or a result to accept. */
		fold: boolean;
		/** Change quand la fiche est rechargée. */
		version: string;
		onchanged: () => void;
	} = $props();

	let st = $state<RereadState | null>(null);
	let chosen = $state<Record<string, boolean>>({});
	/** Preview, with the pages it was made for. */
	let previewed = $state<{ pages: string; preview: RereadPreview } | null>(null);
	let keep = $state<Record<number, boolean>>({});
	let error = $state('');
	let notice = $state('');
	let busy = $state(false);

	const key = (p: { file_id: string; page: number }) => `${p.file_id}:${p.page}`;
	const pct = (q: number | null) =>
		q === null ? '—' : m.reread_percent({ n: formatNumber(Math.round(q * 100)) });

	async function load() {
		try {
			const s = await api.get<RereadState>(`/documents/${documentId}/reread`);
			st = s;
			error = '';
			if (s.latest?.status === 'ready') {
				for (const p of s.latest.result ?? [])
					if (keep[p.number] === undefined) keep[p.number] = p.text !== undefined;
			}
		} catch (e) {
			error = errorMessage(e);
		}
	}

	$effect(() => {
		void documentId;
		void version;
		load();
	});
	// Rereading in progress: tracked until the result, even after a failed check.
	let attempt = $state(0);
	$effect(() => {
		void attempt;
		if (st?.latest?.status !== 'queued') return;
		const t = setTimeout(async () => {
			await load();
			if (st?.latest?.status !== 'queued') onchanged();
			else attempt++;
		}, 3000);
		return () => clearTimeout(t);
	});

	let doubtful = $derived((st?.pages ?? []).filter((p) => p.quality !== null && p.quality < DOUBTFUL_BELOW));
	let selection = $derived(
		(st?.pages ?? []).filter((p) => chosen[key(p)]).map((p) => ({ file_id: p.file_id, page: p.page }))
	);
	const keyOf = (pages: typeof selection) => JSON.stringify(pages);
	// What is sent is what was announced: a preview only counts for the pages it describes (#342).
	let preview = $derived(previewed?.pages === keyOf(selection) ? previewed.preview : null);
	let anyReread = $derived((st?.pages ?? []).some((p) => p.reread));
	let latest = $derived(st?.latest ?? null);
	let missingPages = $derived(
		latest?.status === 'ready' ? (latest.result ?? []).filter((p) => p.text === undefined).map((p) => p.number) : []
	);

	function chooseDoubtful() {
		chosen = {};
		for (const p of doubtful.slice(0, st?.max_pages ?? 20)) if (p.renderable) chosen[key(p)] = true;
	}

	async function run<T>(f: () => Promise<T>, ok?: string) {
		error = '';
		notice = '';
		busy = true;
		try {
			await f();
			if (ok) notice = ok;
		} catch (e) {
			error = errorMessage(e);
		} finally {
			busy = false;
		}
	}

	const askPreview = () =>
		run(async () => {
			const pages = selection;
			const preview = await api.post<RereadPreview>(`/documents/${documentId}/reread/preview`, { pages });
			previewed = { pages: keyOf(pages), preview };
		});
	const send = () =>
		run(async () => {
			await api.post(`/documents/${documentId}/reread`, { pages: selection });
			previewed = null;
			chosen = {};
			keep = {};
			await load();
			onchanged();
		}, m.reread_requested());
	const applyText = (rid: string) =>
		run(async () => {
			const pages = (latest?.result ?? []).filter((p) => keep[p.number]).map((p) => p.number);
			await api.post(`/documents/${documentId}/reread/${rid}/apply`, { pages });
			await load();
			onchanged();
		}, m.reread_applied());
	const discard = (rid: string) =>
		run(async () => {
			await api.post(`/documents/${documentId}/reread/${rid}/discard`, {});
			await load();
		});
	const revert = () =>
		run(async () => {
			await api.post(`/documents/${documentId}/reread/revert`, {});
			await load();
			onchanged();
		}, m.reread_reverted());
</script>

{#if st && (doubtful.length || anyReread || latest || (canWrite && ai?.reread))}
	<FoldCard
		title={m.reread_title()}
		{fold}
		attention={!!error || latest?.status === 'failed' || latest?.status === 'ready'}
	>
		{#snippet badge()}
			{#if doubtful.length}<span class="badge warn-badge">{m.reread_doubtful_badge()}</span>{/if}
		{/snippet}
		{#if error}<p class="error">{error}</p>{/if}
		{#if notice}<p class="success">{notice}</p>{/if}
		{#if doubtful.length}
			<p class="muted small">
				{m.reread_doubtful({ n: doubtful.length })}
			</p>
		{/if}

		{#if latest?.status === 'queued'}
			<p class="info">{m.reread_running()}</p>
		{:else if latest?.status === 'failed'}
			<p class="error">{m.reread_failed({ error: latest.error ?? '' })}</p>
			{#if canWrite}<button class="secondary small" disabled={busy} onclick={() => discard(latest!.id)}>{m.common_close()}</button>{/if}
		{:else if latest?.status === 'ready'}
			<h3>{m.reread_review_title()}</h3>
			<p class="muted small">
				{m.reread_review_help({ cost: formatDollars(latest.cost_micros, 4) })}
			</p>
			{#if missingPages.length > 0}
				<p class="warning" role="alert">
					{m.reread_missing({ pages: missingPages.join(', ') })}
				</p>
			{/if}
			{#each latest.result ?? [] as p (p.number)}
				<div class="compare">
					{#if p.text === undefined}
						<span class="muted">{m.reread_page_missing({ n: p.number })}</span>
					{:else}
						<label class="inline"
							><input type="checkbox" bind:checked={keep[p.number]} disabled={!canWrite} /> {m.reread_page({ n: p.number })}</label
						>
					{/if}
					<div class="cols">
						<div>
							<span class="muted small">{'Tesseract' /* texte-ok */}</span>
							<pre>{p.previous || m.reread_no_text()}</pre>
						</div>
						<div>
							<span class="muted small">{m.reread_by_ai()}</span>
							<pre>{p.text ?? m.reread_not_in_response()}</pre>
						</div>
					</div>
				</div>
			{/each}
			{#if canWrite}
				<div class="row">
					<button disabled={busy || !Object.values(keep).some(Boolean)} onclick={() => applyText(latest!.id)}
						>{m.reread_apply()}</button
					>
					<button class="secondary" disabled={busy} onclick={() => discard(latest!.id)}>{m.reread_discard()}</button>
				</div>
			{/if}
		{/if}

		{#if canWrite && ai?.reread && latest?.status !== 'queued' && latest?.status !== 'ready'}
			<details open={doubtful.length > 0}>
				<summary>{m.reread_open()}</summary>
				<p class="muted small">
					{m.reread_choose_help({ max: st.max_pages })}
					{#if doubtful.length}<button type="button" class="link" onclick={chooseDoubtful}
							>{m.reread_choose_doubtful()}</button
						>{/if}
				</p>
				<ul class="pages">
					{#each st.pages as p (key(p))}
						<li>
							<label class="inline" title={p.renderable ? '' : m.reread_no_image()}
								><input
									type="checkbox"
									bind:checked={chosen[key(p)]}
									disabled={!p.renderable}
								/>
								{m.reread_page({ n: p.number })}
								<span class:low={p.quality !== null && p.quality < DOUBTFUL_BELOW} class="muted small"
									>{pct(p.quality)}</span
								>
								{#if p.reread}<span class="badge">{m.reread_done_badge()}</span>{/if}</label
							>
						</li>
					{/each}
				</ul>
				{#if preview}
					<div class="card warn">
						<p>
							<Rich
								text={m.reread_leaving({
									n: preview.pages.length,
									provider: preview.provider,
									model: preview.model,
									size: formatSize(preview.bytes)
								})}
							/>
						</p>
						<p class="small">
							{m.reread_cost({
								estimated: formatDollars(preview.estimated_cost_micros, 4),
								max: formatDollars(preview.max_cost_micros, 4)
							})}
						</p>
						{#if preview.notes.length}
							<ul class="small">
								{#each preview.notes as n (n.number)}
									<li>
										{m.reread_page_notes({ n: n.number, notes: n.notes.join(', ') })}{#if n.notes.length && n.warnings.length}{m.reread_notes_separator()}{/if}
										{#if n.warnings.length}<strong class="low">{n.warnings.join(m.reread_warnings_separator())}</strong>{/if}
									</li>
								{/each}
							</ul>
						{/if}
						<div class="row">
							<button disabled={busy} onclick={send}>{m.reread_send()}</button>
							<button class="secondary" onclick={() => (previewed = null)}>{m.common_cancel()}</button>
						</div>
					</div>
				{:else}
					<button
						class="secondary small"
						disabled={busy || selection.length === 0 || selection.length > st.max_pages}
						onclick={askPreview}>{selection.length
							? m.reread_ask_pages({ n: selection.length })
							: m.reread_ask_no_page()}</button
					>
				{/if}
			</details>
		{/if}

		{#if canWrite && anyReread && latest?.status !== 'ready'}
			<p class="small">
				{m.reread_pages_done({
					pages: st.pages
						.filter((p) => p.reread)
						.map((p) => p.number)
						.join(', ')
				})}
				<button type="button" class="link" disabled={busy} onclick={revert}>{m.reread_revert()}</button>
			</p>
		{/if}
	</FoldCard>
{/if}

<style>
	.warning {
		border-left: 4px solid var(--warning, #c80);
		padding-left: 0.5rem;
	}
	.small {
		font-size: 0.85rem;
	}
	.inline {
		display: inline-flex;
		align-items: center;
		gap: 0.4rem;
		font-weight: normal;
	}
	.pages {
		list-style: none;
		padding: 0;
		display: flex;
		flex-wrap: wrap;
		gap: 0.25rem 1rem;
	}
	.low {
		color: var(--danger, #b00);
	}
	.cols {
		display: grid;
		grid-template-columns: 1fr 1fr;
		gap: 0.5rem;
	}
	.cols pre {
		white-space: pre-wrap;
		max-height: 18rem;
		overflow: auto;
		font-size: 0.8rem;
	}
	.warn-badge {
		background: var(--warning, #c80);
		color: #fff;
	}
	.link {
		background: none;
		border: none;
		padding: 0;
		color: var(--link, inherit);
		text-decoration: underline;
		cursor: pointer;
	}
</style>
