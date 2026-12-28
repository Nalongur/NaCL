<script setup lang="ts">
// Wait for both surfaces to finish, without waiting on progress indicators inside the drawer.
async function leave(layer: Element, done: () => void) {
  const drawer = layer.querySelector(".create-drawer")!;
  const animations = [...layer.getAnimations(), ...drawer.getAnimations()];
  await Promise.allSettled(animations.map(animation => animation.finished));
  done();
}
</script>

<template>
  <Transition name="drawer" @leave="leave">
    <slot />
  </Transition>
</template>
