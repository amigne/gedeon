<script lang="ts">
	// Recherche par le sens : état du modèle et avancement de la vectorisation (administrateurs).
	import { api, errorMessage } from './api';
	import type { SemanticProgress } from './api';
	import { formatDate, formatNumber, m } from './i18n';
	import Rich from './Rich.svelte';

	let data = $state<SemanticProgress | null>(null);
	let error = $state('');

	async function load() {
		try {
			data = await api.get<SemanticProgress>('/semantic');
			error = '';
		} catch (e) {
			error = errorMessage(e);
		}
	}
	$effect(() => {
		load();
		const t = setInterval(load, 15000);
		return () => clearInterval(t);
	});

	const stateLabels: Record<string, string> = {
		missing: m.semantic_state_missing(),
		downloading: m.semantic_state_downloading(),
		ready: m.semantic_state_ready(),
		error: m.semantic_state_error()
	};
	let percent = $derived(data && data.documents ? Math.floor((100 * data.done) / data.documents) : 0);
</script>

<p class="muted">{m.semantic_intro()}</p>
{#if error}<p class="error">{error}</p>{/if}
{#if data}
	<section class="card">
		{#if !data.enabled}
			<p>
				<Rich text={m.semantic_disabled()} />
			</p>
		{:else}
			<dl>
				<dt>{m.semantic_model()}</dt>
				<dd>
					<code>{data.model}</code>{m.semantic_state_after_model({
						state: data.state ? (stateLabels[data.state] ?? data.state) : m.semantic_waiting_worker()
					})}
					{#if data.state_at}<span class="muted">{m.semantic_since({ date: formatDate(data.state_at) })}</span>{/if}
					{#if data.message}<div class="error">{data.message}</div>{/if}
				</dd>
				<dt>{m.common_documents()}</dt>
				<dd>
					{m.semantic_progress({
						done: formatNumber(data.done),
						total: formatNumber(data.documents),
						percent
					})}
					<progress max={data.documents || 1} value={data.done}></progress>
					{#if data.failed}<div class="error">
							{m.semantic_failed({ count: data.failed })}
						</div>{/if}
				</dd>
			</dl>
			{#if data.done < data.documents}
				<p class="muted">
					{m.semantic_slow()}
				</p>
			{/if}
		{/if}
	</section>
{/if}

<style>
	dl {
		display: grid;
		grid-template-columns: max-content 1fr;
		gap: 0.4rem 1rem;
		margin: 0;
	}
	dt {
		font-weight: 600;
	}
	dd {
		margin: 0;
	}
	progress {
		display: block;
		width: 100%;
		max-width: 24rem;
		margin-top: 0.3rem;
	}
</style>
