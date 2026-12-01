<script module lang="ts">
  let nextId = 0;
</script>

<script lang="ts">
  let { size = 36, class: className = "" }: { size?: number; class?: string } = $props();
  const uid = `fs-mark-${++nextId}`;
</script>

<svg
  class={className}
  width={size}
  height={size}
  viewBox="0 0 64 64"
  fill="none"
  aria-hidden="true"
>
  <defs>
    <linearGradient id="{uid}-bg" x1="32" y1="1" x2="32" y2="63" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#0f294d" />
      <stop offset="50%" stop-color="#242647" />
      <stop offset="100%" stop-color="#5e1f36" />
    </linearGradient>
    <linearGradient id="{uid}-rim" x1="32" y1="1" x2="32" y2="63" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#ffffff" stop-opacity="0.18" />
      <stop offset="100%" stop-color="#ffffff" stop-opacity="0.03" />
    </linearGradient>
    <radialGradient id="{uid}-glow" cx="32" cy="34" r="29" gradientUnits="userSpaceOnUse">
      <stop offset="10%" stop-color="#ff7329" stop-opacity="0.30" />
      <stop offset="55%" stop-color="#e6383d" stop-opacity="0.09" />
      <stop offset="100%" stop-color="#e6383d" stop-opacity="0" />
    </radialGradient>
    <linearGradient id="{uid}-cloud" x1="32" y1="17" x2="28" y2="47" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#ffc729" />
      <stop offset="48%" stop-color="#fc7d21" />
      <stop offset="100%" stop-color="#d92936" />
    </linearGradient>
    <radialGradient id="{uid}-inner" cx="34" cy="26" r="22" gradientUnits="userSpaceOnUse">
      <stop offset="8%" stop-color="#ffd93d" />
      <stop offset="55%" stop-color="#ff8f24" />
      <stop offset="100%" stop-color="#e64029" />
    </radialGradient>
    <linearGradient id="{uid}-billow" x1="18" y1="36" x2="16" y2="46" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#eb3830" />
      <stop offset="100%" stop-color="#a31738" />
    </linearGradient>
    <linearGradient id="{uid}-wisp" x1="51" y1="33" x2="32" y2="47" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#ffe357" />
      <stop offset="45%" stop-color="#fc8a24" />
      <stop offset="100%" stop-color="#d62e2b" />
    </linearGradient>
    <radialGradient id="{uid}-tip" cx="49.2" cy="35.6" r="8.5" gradientUnits="userSpaceOnUse">
      <stop offset="5%" stop-color="#fff085" stop-opacity="0.88" />
      <stop offset="100%" stop-color="#ffad33" stop-opacity="0" />
    </radialGradient>
    <clipPath id="{uid}-clip">
      <rect x="1" y="1" width="62" height="62" rx="14.5" />
    </clipPath>
  </defs>

  <!-- 1. Deep twilight navy-to-burgundy squircle tile -->
  <rect x="1" y="1" width="62" height="62" rx="14.5" fill="url(#{uid}-bg)" />
  <rect x="1" y="1" width="62" height="62" rx="14.5" fill="url(#{uid}-glow)" clip-path="url(#{uid}-clip)" />
  <rect x="1.4" y="1.4" width="61.2" height="61.2" rx="14.1" stroke="url(#{uid}-rim)" stroke-width="0.8" />

  <!-- 2. Sculpted outer sunset cloud silhouette -->
  <path
    d="M17.5 45.2 C12.8 45.2 10.6 41.6 11.4 37.8 C11.9 34.4 14.0 32.3 16.5 31.8 C16.7 26.8 20.4 23.8 24.4 23.6 C27.2 15.6 39.2 15.6 42.4 24.8 C46.8 25.0 49.6 27.8 50.0 31.6 C52.4 32.4 53.6 35.4 52.8 38.4 C52.0 42.6 48.6 45.2 44.2 45.2 L34.2 45.2 C31.4 45.4 29.5 46.8 27.8 48.0 C28.5 46.8 29.2 45.9 29.8 45.2 Z"
    fill="url(#{uid}-cloud)"
  />

  <!-- 3. Inner bright golden-orange dome -->
  <path
    d="M19.4 42.6 C15.6 41.2 14.6 37.2 16.4 34.6 C18.2 29.4 21.8 26.4 25.4 26.2 C28.0 19.4 38.6 19.6 41.4 27.6 C45.4 28.4 47.0 32.6 45.6 36.2 C43.2 40.4 37.6 43.0 31.8 43.2 Z"
    fill="url(#{uid}-inner)"
  />

  <!-- 4. Lower-left sculpted deep-crimson cloud billow shadow -->
  <path
    d="M11.6 38.6 C13.4 35.4 16.4 35.2 18.4 36.6 C21.8 38.6 25.0 43.8 29.8 45.2 L17.5 45.2 C13.2 45.2 11.0 42.0 11.6 38.6 Z"
    fill="url(#{uid}-billow)"
  />

  <!-- 5. Right curling golden flame wisp -->
  <path
    d="M28.0 47.9 C31.2 42.4 34.4 39.4 39.2 36.8 C43.0 34.8 46.2 31.4 49.4 31.9 C52.2 32.6 53.6 35.6 52.7 38.4 C51.8 42.6 48.4 45.2 44.2 45.2 L34.2 45.2 C31.6 45.4 29.8 46.8 28.0 47.9 Z"
    fill="url(#{uid}-wisp)"
  />

  <!-- 6. Crisp soft crest highlight on right wisp tip -->
  <path
    d="M42.0 38.2 C45.2 33.4 49.6 32.2 51.4 35.4 C52.6 38.8 48.8 42.0 44.6 42.6 C42.4 42.8 40.8 40.2 42.0 38.2 Z"
    fill="url(#{uid}-tip)"
  />
</svg>
