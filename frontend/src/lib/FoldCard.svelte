<script lang="ts">
	// Card of the document page; on a phone, it is folded behind its heading (#365).
	import type { Snippet } from 'svelte';
	import { m } from './i18n';

	interface Props {
		title: string;
		/** Number of items, shown in the heading of a folded card. */
		count?: number;
		fold: boolean;
		/** The card shows an error or waits for a decision: it unfolds by itself. */
		attention?: boolean;
		badge?: Snippet;
		children: Snippet;
	}
	let { title, count, fold, attention = false, badge, children }: Props = $props();

	let open = $state(false);
	$effect(() => {
		if (attention) open = true;
	});
</script>

{#if fold}
	<details class="card" bind:open>
		<summary>
			<h2>{count === undefined ? title : m.common_title_count({ title, n: count })} {@render badge?.()}</h2>
		</summary>
		<div class="content">{@render children()}</div>
	</details>
{:else}
	<div class="card">
		<h2>{title} {@render badge?.()}</h2>
		{@render children()}
	</div>
{/if}

<style>
	summary {
		cursor: pointer;
	}
	summary h2 {
		display: inline;
	}
	.content {
		margin-top: 0.75rem;
	}
</style>
