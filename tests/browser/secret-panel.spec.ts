import { test, expect, type Page } from '@playwright/test';

type Snapshot = {
	panel: boolean;
	blocksOnScreen: number;
	cardIndex: number;
	cardInViewport: boolean;
	selected: boolean;
	html: string;
	body: string;
	error: string;
	buttonDisabled: boolean | null;
	buttonText: string;
	unexpected: string[];
	calls: string[];
};

const snapshot = (page: Page) => page.evaluate(() => (window as any).secretFixture.snapshot() as Snapshot);

async function openSecretPanel(page: Page) {
	await page.click('.insert-btn');
	await page.getByRole('button', { name: 'Secret', exact: true }).click();
	await expect(page.locator('.secret-panel')).toBeVisible();
}

async function fillPanel(page: Page) {
	await page.fill('.secret-panel input[type="text"]', 'Card number');
	await page.fill('.secret-panel textarea', '4111 1111 1111 1111');
	await page.fill('.secret-panel input[type="password"] >> nth=0', 'hunter2');
	await page.fill('.secret-panel input[type="password"] >> nth=1', 'hunter2');
}

test.beforeEach(async ({ page }) => {
	await page.goto('/?fixture=secret');
	await page.waitForSelector('.ProseMirror');
});

test('encrypting from the panel stores an encrypted block in the note', async ({ page }) => {
	await openSecretPanel(page);
	await fillPanel(page);

	await page.click('.secret-panel-actions .primary');
	await expect(page.locator('.secret-panel')).toHaveCount(0);

	const after = await snapshot(page);
	expect(after.error).toBe('');
	expect(after.blocksOnScreen).toBe(1);
	// The note stores ciphertext, never the plaintext.
	expect(after.body).toContain('```helix-secret');
	expect(after.body).not.toContain('4111 1111 1111 1111');
	expect(after.body).toContain('"cipher": "AES-256-GCM"');
});

test('the new block lands at the caret and is scrolled into view', async ({ page }) => {
	// Put the caret in the middle of the note, the way a user starts writing.
	await page.locator('.ProseMirror p').nth(5).click();
	const caretIndex = await page.evaluate(() => {
		const paragraphs = [...document.querySelectorAll('.ProseMirror > *')];
		const target = document.querySelectorAll('.ProseMirror p')[5];
		return paragraphs.indexOf(target);
	});

	await openSecretPanel(page);
	await fillPanel(page);
	await page.click('.secret-panel-actions .primary');
	// Key derivation takes a moment; the panel closes only once the block is in the note.
	await expect(page.locator('.secret-panel')).toHaveCount(0);

	const after = await snapshot(page);
	expect(after.blocksOnScreen).toBe(1);
	expect(after.cardIndex).toBe(caretIndex + 1);
	expect(after.cardInViewport).toBe(true);
	expect(after.selected).toBe(true);
});

test('an empty secret text is reported instead of being ignored', async ({ page }) => {
	await openSecretPanel(page);
	await page.fill('.secret-panel input[type="password"] >> nth=0', 'hunter2');
	await page.fill('.secret-panel input[type="password"] >> nth=1', 'hunter2');
	await page.click('.secret-panel-actions .primary');

	await expect(page.locator('.secret-panel')).toBeVisible();
	await expect(page.locator('.secret-modal-error')).toHaveText('Secret text is required.');
	expect((await snapshot(page)).blocksOnScreen).toBe(0);
});

test('mismatched passphrases keep the draft and explain why', async ({ page }) => {
	await openSecretPanel(page);
	await page.fill('.secret-panel textarea', 'something private');
	await page.fill('.secret-panel input[type="password"] >> nth=0', 'hunter2');
	await page.fill('.secret-panel input[type="password"] >> nth=1', 'hunter3');
	await page.click('.secret-panel-actions .primary');

	await expect(page.locator('.secret-modal-error')).toHaveText('Passphrases do not match.');
	await expect(page.locator('.secret-panel textarea')).toHaveValue('something private');
});
