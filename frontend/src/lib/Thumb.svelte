<script lang="ts">
	// Miniature d'un document dans une liste (lien vers sa fiche, ignoré au clavier).
	let {
		id,
		fileId,
		small = false
	}: { id: string; fileId: string | null; small?: boolean } = $props();
</script>

<a href="/documents/{id}" tabindex="-1" aria-hidden="true">
	{#if fileId}
		<img class="thumb" class:small src="/api/v1/documents/{id}/files/{fileId}/thumbnail" alt="" loading="lazy" />
	{:else}
		<span class="thumb placeholder" class:small></span>
	{/if}
</a>

<style>
	.thumb {
		display: block;
		width: 3rem;
		height: 4rem;
		object-fit: cover;
		object-position: top;
		border: 1px solid var(--border);
		border-radius: 4px;
		background: #fff;
	}
	.thumb.small {
		width: 2rem;
		height: 2.6rem;
	}
	.thumb.placeholder {
		background: var(--bg);
	}
</style>
