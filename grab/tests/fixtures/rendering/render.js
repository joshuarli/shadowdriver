document.getElementById('rendered').textContent = 'Rendered by fixture JavaScript with settled DOM content.';
const stylesheet = document.createElement('link');
stylesheet.rel = 'stylesheet';
stylesheet.media = 'all';
stylesheet.href = '/dynamic.css';
document.body.appendChild(stylesheet);
const observer = new IntersectionObserver(() => setTimeout(() => {
    document.getElementById('revealed').classList.add('is-visible');
}, 100));
observer.observe(document.getElementById('revealed'));
setTimeout(() => {
    customElements.define('delayed-card', class extends HTMLElement {
        connectedCallback() { this.textContent = 'custom element upgraded'; }
    });
}, 150);
setTimeout(() => {
    const font = new FontFace('Delayed Fixture', 'local("Arial")');
    document.fonts.add(font);
    font.load().catch(() => {});
}, 250);
const closedRoot = document.getElementById('closed-widget').attachShadow({mode: 'closed'});
closedRoot.innerHTML = '<style>:host { display:block; color:rgb(4,5,6); }</style><span>closed shadow content</span>';
const carousel = document.querySelector('#fixture-carousel .flickity-slider');
carousel.style.transform = 'translate3d(-240px, 0, 0)';
carousel.style.left = '-240px';
