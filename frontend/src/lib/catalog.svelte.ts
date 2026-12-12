import { api, type Category, type Correspondent, type Field, type Tag } from './api';

/** Catalogue de classement partagé par les pages (chargé une fois, rechargé après modification). */
class CatalogState {
	categories = $state<Category[]>([]);
	fields = $state<Field[]>([]);
	correspondents = $state<Correspondent[]>([]);
	tags = $state<Tag[]>([]);
	loaded = $state(false);

	async load(force = false) {
		if (this.loaded && !force) return;
		const [categories, fields, correspondents, tags] = await Promise.all([
			api.get<Category[]>('/categories'),
			api.get<Field[]>('/fields'),
			api.get<Correspondent[]>('/correspondents'),
			api.get<Tag[]>('/tags')
		]);
		this.categories = categories;
		this.fields = fields;
		this.correspondents = correspondents;
		this.tags = tags;
		this.loaded = true;
	}

	category(id: string | null) {
		return this.categories.find((c) => c.id === id);
	}
	correspondent(id: string | null) {
		return this.correspondents.find((c) => c.id === id);
	}
	tag(id: string) {
		return this.tags.find((t) => t.id === id);
	}
	field(id: string) {
		return this.fields.find((f) => f.id === id);
	}
}

export const catalog = new CatalogState();
