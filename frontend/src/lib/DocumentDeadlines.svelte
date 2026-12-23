<script lang="ts">
	// Fiche : échéances du document, traitées ou reportées (F-50).
	import { api, daysUntil, dueLabel, errorMessage, type Deadline } from './api';
	import { formatDate, formatDay, m } from './i18n';

	interface Props {
		documentId: string;
		canWrite: boolean;
		/** Change quand le document est enregistré (dates modifiées). */
		version?: string;
	}
	let { documentId, canWrite, version }: Props = $props();

	let items = $state<Deadline[]>([]);
	let error = $state('');
	let postponing = $state<string | null>(null);
	let newDate = $state('');

	async function load() {
		try {
			items = await api.get<Deadline[]>(`/deadlines/${documentId}`);
			error = '';
		} catch (e) {
			error = errorMessage(e);
		}
	}
	$effect(() => {
		void version;
		load();
	});

	async function act(d: Deadline, body: Record<string, unknown>) {
		error = '';
		try {
			await api.post(`/deadlines/${documentId}/${d.field_id}`, body);
			postponing = null;
			await load();
		} catch (e) {
			error = errorMessage(e);
		}
	}
</script>

{#if items.length || error}
	<section class="card deadlines">
		<h2>{m.doc_deadlines_title()}</h2>
		{#if error}<p class="error">{error}</p>{/if}
		<ul>
			{#each items as d (d.field_id)}
				<li>
					<div>
						<strong>{d.field_name}</strong>{m.doc_deadlines_date({ date: formatDay(d.effective_date) })}
						{#if d.done_at}
							<span class="badge">{m.doc_deadlines_done_on({ date: formatDate(d.done_at) })}</span>
						{:else}
							<span class:late={daysUntil(d.effective_date) < 0}
								>({dueLabel(d.effective_date)})</span
							>
						{/if}
						{#if d.postponed_to}<span class="muted">{m.doc_deadlines_postponed({ date: formatDay(d.due_date) })}</span>{/if}
						<span class="muted small">· {m.doc_deadlines_reminder({ n: d.remind_days })}</span>
					</div>
					{#if canWrite}
						<div class="row">
							{#if d.done_at || d.postponed_to}
								<button class="secondary small" onclick={() => act(d, { action: 'reopen' })}
									>{d.done_at ? m.doc_deadlines_reopen() : m.doc_deadlines_undo_postpone()}</button
								>
							{/if}
							{#if !d.done_at}
								<button class="secondary small" onclick={() => act(d, { action: 'done' })}>{m.doc_deadlines_mark_done()}</button>
								{#if postponing === d.field_id}
									<form
										class="row"
										onsubmit={(e) => {
											e.preventDefault();
											act(d, { action: 'postpone', to: newDate });
										}}
									>
										<input type="date" aria-label={m.doc_deadlines_postpone_to()} bind:value={newDate} required />
										<button class="small">{m.doc_deadlines_postpone()}</button>
										<button type="button" class="secondary small" onclick={() => (postponing = null)}>{m.common_cancel()}</button>
									</form>
								{:else}
									<button
										class="secondary small"
										onclick={() => {
											postponing = d.field_id;
											newDate = '';
										}}>{m.doc_deadlines_postpone_open()}</button
									>
								{/if}
							{/if}
						</div>
					{/if}
				</li>
			{/each}
		</ul>
	</section>
{/if}

<style>
	ul {
		list-style: none;
		padding: 0;
		margin: 0;
		display: grid;
		gap: 0.6rem;
	}
	li {
		display: flex;
		flex-wrap: wrap;
		justify-content: space-between;
		gap: 0.4rem;
	}
	.late {
		color: var(--danger);
	}
	.small {
		font-size: 0.85rem;
	}
</style>
