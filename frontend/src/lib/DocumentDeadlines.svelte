<script lang="ts">
	// Fiche : échéances du document, traitées ou reportées (F-50).
	import { api, daysUntil, dueLabel, errorMessage, formatDate, formatDay, type Deadline } from './api';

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
		<h2>Échéances</h2>
		{#if error}<p class="error">{error}</p>{/if}
		<ul>
			{#each items as d (d.field_id)}
				<li>
					<div>
						<strong>{d.field_name}</strong> : {formatDay(d.effective_date)}
						{#if d.done_at}
							<span class="badge">traitée le {formatDate(d.done_at)}</span>
						{:else}
							<span class:late={daysUntil(d.effective_date) < 0}
								>({dueLabel(d.effective_date)})</span
							>
						{/if}
						{#if d.postponed_to}<span class="muted">reportée, prévue le {formatDay(d.due_date)}</span>{/if}
						<span class="muted small">· rappel {d.remind_days} jour{d.remind_days > 1 ? 's' : ''} avant</span>
					</div>
					{#if canWrite}
						<div class="row">
							{#if d.done_at || d.postponed_to}
								<button class="secondary small" onclick={() => act(d, { action: 'reopen' })}
									>{d.done_at ? 'Rouvrir' : 'Annuler le report'}</button
								>
							{/if}
							{#if !d.done_at}
								<button class="secondary small" onclick={() => act(d, { action: 'done' })}>Marquer traitée</button>
								{#if postponing === d.field_id}
									<form
										class="row"
										onsubmit={(e) => {
											e.preventDefault();
											act(d, { action: 'postpone', to: newDate });
										}}
									>
										<input type="date" aria-label="Reporter au" bind:value={newDate} required />
										<button class="small">Reporter</button>
										<button type="button" class="secondary small" onclick={() => (postponing = null)}>Annuler</button>
									</form>
								{:else}
									<button
										class="secondary small"
										onclick={() => {
											postponing = d.field_id;
											newDate = '';
										}}>Reporter…</button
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
