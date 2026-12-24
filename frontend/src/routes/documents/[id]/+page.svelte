<script lang="ts">
	import { page } from '$app/state';
	import DocumentView from './DocumentView.svelte';
</script>

<!-- Une instance par document : une réponse arrivée après être passé au document suivant
     ne peut ni s'afficher, ni s'enregistrer, ni se confirmer sur celui-ci. -->
{#key page.params.id}
	<DocumentView />
{/key}
