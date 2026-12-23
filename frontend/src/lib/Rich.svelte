<script lang="ts">
	// Message avec mise en forme : **gras**, `code` et [lien](0), où 0 est l'indice de
	// l'adresse dans `links`. Rien n'est interprété comme du HTML. Ne pas y insérer de
	// texte venant des utilisateurs : ses astérisques seraient pris pour une mise en forme.
	let { text, links = [] }: { text: string; links?: string[] } = $props();

	let parts = $derived(
		text
			.split(/(\*\*[^*]+\*\*|`[^`]+`|\[[^\]]+\]\(\d+\))/)
			.filter(Boolean)
			.map((s) => {
				const link = /^\[(.+)\]\((\d+)\)$/.exec(s);
				if (link) return { kind: 'link', text: link[1], href: links[Number(link[2])] };
				if (/^\*\*.+\*\*$/.test(s)) return { kind: 'bold', text: s.slice(2, -2) };
				if (/^`.+`$/.test(s)) return { kind: 'code', text: s.slice(1, -1) };
				return { kind: 'text', text: s };
			})
	);
</script>

{#each parts as p, i (i)}{#if p.kind === 'link'}<a href={p.href}>{p.text}</a
		>{:else if p.kind === 'bold'}<strong>{p.text}</strong>{:else if p.kind === 'code'}<code>{p.text}</code
		>{:else}{p.text}{/if}{/each}
