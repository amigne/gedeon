<script lang="ts">
	import '../app.css';
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { Dialog, listQuery, saved, session } from '#lib';
	import type { LayoutProps } from './$types';

	let { children }: LayoutProps = $props();

	const publicPaths = ['/connexion'];
	let isPublic = $derived(publicPaths.includes(page.url.pathname));

	// Au démarrage : récupère la session, sinon redirige vers la connexion.
	$effect(() => {
		if (session.loaded) return;
		session.load().then((user) => {
			if (!user && !publicPaths.includes(page.url.pathname)) goto('/connexion');
		});
	});

	// Recherches enregistrées de l'utilisateur connecté (épinglées dans le menu).
	$effect(() => {
		if (session.user) saved.load(true).catch(() => {});
		else saved.reset();
	});
	let currentList = $derived(page.url.pathname === '/documents' ? listQuery(page.url.searchParams) : null);

	// Accès direct à une page protégée après déconnexion.
	$effect(() => {
		if (session.loaded && !session.user && !isPublic) goto('/connexion');
	});
</script>

<svelte:head>
	<link rel="icon" href="/favicon.svg" />
</svelte:head>

{#if isPublic}
	{@render children()}
{:else if session.user}
	<header>
		<nav>
			<a class="brand" href="/">Gedeon</a>
			<a href="/documents" class:active={page.url.pathname.startsWith('/documents')}>Documents</a>
			<a href="/dossiers" class:active={page.url.pathname.startsWith('/dossiers')}>Dossiers</a>
			{#each saved.pinned as s (s.id)}
				<a href="/documents?{s.query}" class="pinned" class:active={currentList === s.query} title="Recherche enregistrée"
					>{s.name}</a
				>
			{/each}
			{#if session.user.role !== 'reader'}
				<a href="/parametres" class:active={page.url.pathname.startsWith('/parametres')}
					>Paramètres</a
				>
			{/if}
			{#if session.user.role === 'admin'}
				<a href="/admin/utilisateurs" class:active={page.url.pathname.startsWith('/admin/utilisateurs')}
					>Utilisateurs</a
				>
				<a href="/admin/journal" class:active={page.url.pathname.startsWith('/admin/journal')}
					>Journal</a
				>
			{/if}
		</nav>
		<div class="user">
			<a href="/compte" class:active={page.url.pathname === '/compte'}>{session.user.display_name}</a>
			<button class="secondary small" onclick={() => session.logout()}>Déconnexion</button>
		</div>
	</header>
	<main>
		{@render children()}
	</main>
	<Dialog />
{:else}
	<p class="loading muted">Chargement…</p>
{/if}

<style>
	header {
		display: flex;
		justify-content: space-between;
		align-items: center;
		gap: 1rem;
		flex-wrap: wrap;
		padding: 0.6rem 1.25rem;
		background: var(--surface);
		border-bottom: 1px solid var(--border);
	}

	nav,
	.user {
		display: flex;
		align-items: center;
		gap: 1rem;
	}

	nav a,
	.user a {
		color: var(--muted);
		text-decoration: none;
	}

	nav a.pinned::before {
		content: '⌕ ';
		opacity: 0.7;
	}
	nav a.active,
	.user a.active,
	nav a:hover,
	.user a:hover {
		color: var(--text);
	}

	.brand {
		font-weight: 700;
		color: var(--accent) !important;
		margin-right: 0.5rem;
	}

	main {
		max-width: 80rem;
		margin: 1.5rem auto;
		padding: 0 1rem;
	}

	.loading {
		text-align: center;
		margin-top: 4rem;
	}
</style>
