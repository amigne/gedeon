<script lang="ts">
	// Accueil : échéances en retard et à venir (F-51).
	import { api, dueLabel, errorMessage, type Deadline } from './api';
	import { formatDay, m } from './i18n';
	import Rich from './Rich.svelte';
	import { session } from './session.svelte';

	interface Upcoming {
		overdue: Deadline[];
		upcoming: Deadline[];
		days: number;
	}
	// Last period chosen by this account (#366).
	let days = $state(session.user?.deadline_days ?? 30);
	let data = $state<Upcoming | null>(null);
	let loadError = $state('');
	let saveError = $state('');

	$effect(() => {
		// Period changed before the answer: the older one is ignored (#345).
		let current = true;
		loadError = '';
		api
			.get<Upcoming>(`/deadlines?days=${days}`)
			.then((d) => current && (data = d))
			.catch((e) => current && (loadError = errorMessage(e)));
		return () => (current = false);
	});

	// One request at a time, always with the last choice: two quick changes cannot be saved in
	// the wrong order.
	let saving = false;
	async function save() {
		if (saving) return;
		saving = true;
		saveError = '';
		try {
			while (session.user && session.user.deadline_days !== days) {
				const user = session.user;
				const chosen = days;
				await api.put('/auth/deadline-period', { days: chosen });
				user.deadline_days = chosen;
			}
		} catch (e) {
			saveError = errorMessage(e);
		} finally {
			saving = false;
		}
	}
</script>

<div class="card">
	<div class="row head">
		<h2>{m.deadlines_card_title()}</h2>
		<select aria-label={m.deadlines_card_period()} bind:value={days} onchange={save}>
			<option value={7}>{m.deadlines_card_days({ n: 7 })}</option>
			<option value={30}>{m.deadlines_card_days({ n: 30 })}</option>
			<option value={90}>{m.deadlines_card_quarter()}</option>
			<option value={365}>{m.deadlines_card_year()}</option>
		</select>
	</div>
	{#if loadError}<p class="error">{loadError}</p>{/if}
	{#if saveError && saveError !== loadError}<p class="error">{saveError}</p>{/if}
	{#if data}
		{#if data.overdue.length === 0 && data.upcoming.length === 0}
			<p class="muted">{m.deadlines_card_empty()}</p>
		{:else}
			<div class="table-wrap">
				<table>
					<tbody>
						{#each data.overdue as d (d.document_id + d.field_id)}
							<tr class="late">
								<td class="nowrap">{formatDay(d.effective_date)}</td>
								<td class="nowrap"><strong>{m.deadlines_card_late()}</strong> · {dueLabel(d.effective_date)}</td>
								<td><a href="/documents/{d.document_id}">{d.title}</a></td>
								<td class="muted">{d.postponed_to ? m.deadlines_card_postponed({ field: d.field_name }) : d.field_name}</td>
							</tr>
						{/each}
						{#each data.upcoming as d (d.document_id + d.field_id)}
							<tr>
								<td class="nowrap">{formatDay(d.effective_date)}</td>
								<td class="nowrap muted">{dueLabel(d.effective_date)}</td>
								<td><a href="/documents/{d.document_id}">{d.title}</a></td>
								<td class="muted">{d.postponed_to ? m.deadlines_card_postponed({ field: d.field_name }) : d.field_name}</td>
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
			<p class="muted small">
				<Rich
					text={m.deadlines_card_footer()}
					links={[`/documents?deadline_before=${data.upcoming.at(-1)?.effective_date ?? ''}`]}
				/>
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
	td a {
		overflow-wrap: anywhere;
	}
</style>
