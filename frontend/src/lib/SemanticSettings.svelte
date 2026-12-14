<script lang="ts">
	// Recherche par le sens : état du modèle et avancement de la vectorisation (administrateurs).
	import { api, errorMessage, formatDate } from './api';
	import type { SemanticProgress } from './api';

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
		missing: 'pas encore téléchargé',
		downloading: 'téléchargement en cours (environ 250 Mo)',
		ready: 'prêt',
		error: 'indisponible'
	};
	let percent = $derived(data && data.documents ? Math.floor((100 * data.done) / data.documents) : 0);
</script>

<p class="muted">
	La recherche par le sens trouve aussi les documents qui ne contiennent pas les mots cherchés (« note de courant »
	trouve une facture d’électricité). Elle s’ajoute au plein texte, sans le remplacer. Le modèle tourne sur ce
	serveur : aucun texte ne sort de la machine.
</p>
{#if error}<p class="error">{error}</p>{/if}
{#if data}
	<section class="card">
		{#if !data.enabled}
			<p>
				<strong>Désactivée.</strong> Pour l’activer, ajoutez <code>enabled = true</code> dans la section
				<code>[semantic]</code> de la configuration (ou <code>GEDEON_SEMANTIC__ENABLED=true</code>), puis redémarrez
				le serveur et le worker. Le modèle est téléchargé une fois (environ 250 Mo) et occupe environ 400 Mo de
				mémoire dans le worker.
			</p>
		{:else}
			<dl>
				<dt>Modèle</dt>
				<dd>
					<code>{data.model}</code> :
					{data.state ? stateLabels[data.state] ?? data.state : 'en attente du worker'}
					{#if data.state_at}<span class="muted">(depuis le {formatDate(data.state_at)})</span>{/if}
					{#if data.message}<div class="error">{data.message}</div>{/if}
				</dd>
				<dt>Documents</dt>
				<dd>
					{data.done.toLocaleString('fr-CH')} sur {data.documents.toLocaleString('fr-CH')} pris en compte
					({percent} %)
					<progress max={data.documents || 1} value={data.done}></progress>
					{#if data.failed}<div class="error">
							{data.failed} en échec (nouvel essai le lendemain, ou dès que le texte change)
						</div>{/if}
				</dd>
			</dl>
			{#if data.done < data.documents}
				<p class="muted">
					Le worker traite les documents quand il n’a rien de plus urgent (environ 2 secondes par page de texte
					sur deux processeurs). Les documents récents passent en premier ; ceux qui ne sont pas encore pris en
					compte restent trouvables par le plein texte.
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
