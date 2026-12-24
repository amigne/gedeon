<script lang="ts">
	// Format des pages des PDF produits par Gedeon (administrateurs).
	import { api, errorMessage } from './api';
	import { m } from './i18n';
	import Rich from './Rich.svelte';

	interface Settings {
		page_format: 'a4' | 'letter';
	}

	let data = $state<Settings | null>(null);
	let format = $state<Settings['page_format']>('a4');
	let error = $state('');
	let notice = $state('');
	let busy = $state(false);

	function fill(s: Settings) {
		data = s;
		format = s.page_format;
	}

	$effect(() => {
		api
			.get<Settings>('/settings/rendering')
			.then(fill)
			.catch((e) => (error = errorMessage(e)));
	});

	async function save(e: SubmitEvent) {
		e.preventDefault();
		busy = true;
		error = notice = '';
		try {
			fill(await api.put<Settings>('/settings/rendering', { page_format: format }));
			notice = m.rendering_saved();
		} catch (e) {
			error = errorMessage(e);
		} finally {
			busy = false;
		}
	}
</script>

{#if error}<p class="error">{error}</p>{/if}
{#if notice}<p class="success">{notice}</p>{/if}

{#if data}
	<form class="card" onsubmit={save}>
		<h2>{m.rendering_title()}</h2>
		<p class="muted small">
			<Rich text={m.rendering_intro()} />
		</p>
		<label
			>{m.rendering_format()}
			<select bind:value={format}>
				<option value="a4">{m.rendering_a4()}</option>
				<option value="letter">{m.rendering_letter()}</option>
			</select>
		</label>
		<p class="muted small">
			{m.rendering_next()}
		</p>
		<div class="row">
			<button disabled={busy || format === data.page_format}>{m.common_save()}</button>
		</div>
	</form>
{/if}
