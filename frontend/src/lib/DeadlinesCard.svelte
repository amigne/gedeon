<script lang="ts">
	// Accueil : échéances en retard et à venir (F-51).
	import { api, dueLabel, errorMessage, formatDay, type Deadline } from './api';

	interface Upcoming {
		overdue: Deadline[];
		upcoming: Deadline[];
		days: number;
	}
	let days = $state(30);
	let data = $state<Upcoming | null>(null);
	let error = $state('');

	$effect(() => {
		api
			.get<Upcoming>(`/deadlines?days=${days}`)
			.then((d) => (data = d))
			.catch((e) => (error = errorMessage(e)));
	});
</script>

<div class="card">
	<div class="row head">
		<h2>Échéances à venir</h2>
		<select aria-label="Période" bind:value={days}>
			<option value={7}>7 jours</option>
			<option value={30}>30 jours</option>
			<option value={90}>3 mois</option>
			<option value={365}>1 an</option>
		</select>
	</div>
	{#if error}<p class="error">{error}</p>{/if}
	{#if data}
		{#if data.overdue.length === 0 && data.upcoming.length === 0}
			<p class="muted">Aucune échéance dans cette période.</p>
		{:else}
			<table>
				<tbody>
					{#each data.overdue as d (d.document_id + d.field_id)}
						<tr class="late">
							<td class="nowrap">{formatDay(d.effective_date)}</td>
							<td class="nowrap"><strong>en retard</strong> · {dueLabel(d.effective_date)}</td>
							<td><a href="/documents/{d.document_id}">{d.title}</a></td>
							<td class="muted">{d.field_name}{d.postponed_to ? ' (reportée)' : ''}</td>
						</tr>
					{/each}
					{#each data.upcoming as d (d.document_id + d.field_id)}
						<tr>
							<td class="nowrap">{formatDay(d.effective_date)}</td>
							<td class="nowrap muted">{dueLabel(d.effective_date)}</td>
							<td><a href="/documents/{d.document_id}">{d.title}</a></td>
							<td class="muted">{d.field_name}{d.postponed_to ? ' (reportée)' : ''}</td>
						</tr>
					{/each}
				</tbody>
			</table>
			<p class="muted small">
				En retard : 30 derniers jours. <a href="/documents?deadline_before={data.upcoming.at(-1)?.effective_date ?? ''}"
					>Voir dans la liste</a
				>
			</p>
		{/if}
	{/if}
</div>

<style>
	.head {
		justify-content: space-between;
		align-items: center;
	}
	.head h2 {
		margin: 0;
	}
	.late td {
		color: var(--danger);
	}
	.late a {
		color: inherit;
	}
	.small {
		font-size: 0.85rem;
	}
	.nowrap {
		white-space: nowrap;
	}
</style>
