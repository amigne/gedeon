<script lang="ts">
	// Format des pages des PDF produits par Gedeon (administrateurs).
	import { api, errorMessage } from './api';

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
			notice = 'Format enregistré.';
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
		<h2>Format des pages générées</h2>
		<p class="muted small">
			Gedeon produit lui-même un PDF pour les fichiers texte (<code>.txt</code>, <code>.md</code>) : aperçu,
			vignette, archive et envoi par e-mail. Les fichiers originaux et les documents numérisés ne sont pas
			concernés.
		</p>
		<label
			>Format
			<select bind:value={format}>
				<option value="a4">A4 (210 × 297 mm)</option>
				<option value="letter">Letter (8,5 × 11 pouces)</option>
			</select>
		</label>
		<p class="muted small">
			S’applique aux prochains rendus. Un document déjà traité garde son format jusqu’à ce que son traitement soit
			relancé.
		</p>
		<div class="row">
			<button disabled={busy || format === data.page_format}>Enregistrer</button>
		</div>
	</form>
{/if}
