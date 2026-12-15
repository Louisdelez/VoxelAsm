# vulkan.s — initialisation Vulkan (via MoltenVK) et rendu d'une image.
#
#   void vk_init(void *metal_layer)
#   void vk_draw_frame(const float clear_rgba[4])
#   void vk_shutdown(void)
#
# Les structures Vulkan sont décrites en données statiques avec leurs décalages en commentaire ;
# les champs connus seulement à l'exécution sont remplis juste avant l'appel.

        .intel_syntax noprefix
        .include "vk.inc"

        .section __TEXT,__cstring
app_name:               .asciz "VoxelAsm"
ext_surface:            .asciz "VK_KHR_surface"
ext_metal_surface:      .asciz "VK_EXT_metal_surface"
ext_swapchain:          .asciz "VK_KHR_swapchain"
ext_portability:        .asciz "VK_KHR_portability_subset"
fmt_gpu:                .asciz "GPU : %s\n"
fmt_swapchain:          .asciz "Swapchain : %ux%u, %u images\n"
msg_no_gpu:             .asciz "aucun GPU compatible Vulkan avec affichage"

# --- Structures statiques -------------------------------------------------------------------
        .section __DATA,__data
        .p2align 3
instance_exts:          .quad ext_surface, ext_metal_surface
device_exts:            .quad ext_swapchain, ext_portability

app_info:                                   # VkApplicationInfo (48)
        .long VK_ST_APPLICATION_INFO, 0     #  0 sType
        .quad 0                             #  8 pNext
        .quad app_name                      # 16 pApplicationName
        .long 1, 0                          # 24 applicationVersion
        .quad app_name                      # 32 pEngineName
        .long 1                             # 40 engineVersion
        .long VK_API_VERSION_1_3            # 44 apiVersion

instance_ci:                                # VkInstanceCreateInfo (64)
        .long VK_ST_INSTANCE_CREATE_INFO, 0
        .quad 0                             #  8 pNext
        .long 0, 0                          # 16 flags
        .quad app_info                      # 24 pApplicationInfo
        .long 0, 0                          # 32 enabledLayerCount
        .quad 0                             # 40 ppEnabledLayerNames
        .long 2, 0                          # 48 enabledExtensionCount
        .quad instance_exts                 # 56 ppEnabledExtensionNames

metal_surface_ci:                           # VkMetalSurfaceCreateInfoEXT (32)
        .long VK_ST_METAL_SURFACE_CREATE_INFO_EXT, 0
        .quad 0                             #  8 pNext
        .long 0, 0                          # 16 flags
        .quad 0                             # 24 pLayer            ← rempli

queue_priority:         .float 1.0, 0.0

queue_ci:                                   # VkDeviceQueueCreateInfo (40)
        .long VK_ST_DEVICE_QUEUE_CREATE_INFO, 0
        .quad 0                             #  8 pNext
        .long 0                             # 16 flags
        .long 0                             # 20 queueFamilyIndex  ← rempli
        .long 1, 0                          # 24 queueCount
        .quad queue_priority                # 32 pQueuePriorities

device_ci:                                  # VkDeviceCreateInfo (72)
        .long VK_ST_DEVICE_CREATE_INFO, 0
        .quad 0                             #  8 pNext
        .long 0                             # 16 flags
        .long 1                             # 20 queueCreateInfoCount
        .quad queue_ci                      # 24 pQueueCreateInfos
        .long 0, 0                          # 32 enabledLayerCount
        .quad 0                             # 40 ppEnabledLayerNames
        .long 2, 0                          # 48 enabledExtensionCount
        .quad device_exts                   # 56 ppEnabledExtensionNames
        .quad 0                             # 64 pEnabledFeatures

swapchain_ci:                               # VkSwapchainCreateInfoKHR (104)
        .long VK_ST_SWAPCHAIN_CREATE_INFO_KHR, 0
        .quad 0                             #  8 pNext
        .long 0, 0                          # 16 flags
        .quad 0                             # 24 surface           ← rempli
        .long 0                             # 32 minImageCount     ← rempli
        .long 0                             # 36 imageFormat       ← rempli
        .long 0                             # 40 imageColorSpace   ← rempli
        .long 0, 0                          # 44 imageExtent w, h  ← rempli
        .long 1                             # 52 imageArrayLayers
        .long VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT # 56 imageUsage
        .long 0                             # 60 imageSharingMode (exclusif)
        .long 0, 0                          # 64 queueFamilyIndexCount
        .quad 0                             # 72 pQueueFamilyIndices
        .long 0                             # 80 preTransform      ← rempli
        .long VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR # 84 compositeAlpha
        .long VK_PRESENT_MODE_FIFO_KHR      # 88 presentMode (synchro verticale)
        .long 1                             # 92 clipped
        .quad 0                             # 96 oldSwapchain

image_view_ci:                              # VkImageViewCreateInfo (80)
        .long VK_ST_IMAGE_VIEW_CREATE_INFO, 0
        .quad 0                             #  8 pNext
        .long 0, 0                          # 16 flags
        .quad 0                             # 24 image             ← rempli
        .long VK_IMAGE_VIEW_TYPE_2D         # 32 viewType
        .long 0                             # 36 format            ← rempli
        .long 0, 0, 0, 0                    # 40 components (identité)
        .long VK_IMAGE_ASPECT_COLOR_BIT     # 56 aspectMask
        .long 0, 1, 0, 1                    # 60 baseMip, levelCount, baseLayer, layerCount
        .long 0

color_attachment:                           # VkAttachmentDescription (36)
        .long 0                             #  0 flags
        .long 0                             #  4 format            ← rempli
        .long VK_SAMPLE_COUNT_1_BIT         #  8 samples
        .long VK_ATTACHMENT_LOAD_OP_CLEAR   # 12 loadOp
        .long VK_ATTACHMENT_STORE_OP_STORE  # 16 storeOp
        .long VK_ATTACHMENT_LOAD_OP_DONT_CARE  # 20 stencilLoadOp
        .long VK_ATTACHMENT_STORE_OP_DONT_CARE # 24 stencilStoreOp
        .long VK_IMAGE_LAYOUT_UNDEFINED     # 28 initialLayout
        .long VK_IMAGE_LAYOUT_PRESENT_SRC_KHR # 32 finalLayout

color_ref:                                  # VkAttachmentReference (8)
        .long 0, VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL

        .p2align 3
subpass:                                    # VkSubpassDescription (72)
        .long 0, 0                          #  0 flags, pipelineBindPoint (graphique)
        .long 0, 0                          #  8 inputAttachmentCount
        .quad 0                             # 16 pInputAttachments
        .long 1, 0                          # 24 colorAttachmentCount
        .quad color_ref                     # 32 pColorAttachments
        .quad 0                             # 40 pResolveAttachments
        .quad 0                             # 48 pDepthStencilAttachment
        .long 0, 0                          # 56 preserveAttachmentCount
        .quad 0                             # 64 pPreserveAttachments

subpass_dependency:                         # VkSubpassDependency (28)
        .long VK_SUBPASS_EXTERNAL, 0
        .long VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT, VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT
        .long 0, VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT
        .long 0

        .p2align 3
render_pass_ci:                             # VkRenderPassCreateInfo (64)
        .long VK_ST_RENDER_PASS_CREATE_INFO, 0
        .quad 0                             #  8 pNext
        .long 0, 1                          # 16 flags, 20 attachmentCount
        .quad color_attachment              # 24 pAttachments
        .long 1, 0                          # 32 subpassCount
        .quad subpass                       # 40 pSubpasses
        .long 1, 0                          # 48 dependencyCount
        .quad subpass_dependency            # 56 pDependencies

framebuffer_ci:                             # VkFramebufferCreateInfo (64)
        .long VK_ST_FRAMEBUFFER_CREATE_INFO, 0
        .quad 0                             #  8 pNext
        .long 0, 0                          # 16 flags
        .quad 0                             # 24 renderPass        ← rempli
        .long 1, 0                          # 32 attachmentCount
        .quad 0                             # 40 pAttachments      ← rempli
        .long 0, 0                          # 48 width, height     ← rempli
        .long 1, 0                          # 56 layers

cmd_pool_ci:                                # VkCommandPoolCreateInfo (24)
        .long VK_ST_COMMAND_POOL_CREATE_INFO, 0
        .quad 0
        .long VK_COMMAND_POOL_RESET_COMMAND_BUFFER_BIT # 16 flags
        .long 0                             # 20 queueFamilyIndex  ← rempli

cmd_alloc_info:                             # VkCommandBufferAllocateInfo (32)
        .long VK_ST_COMMAND_BUFFER_ALLOCATE_INFO, 0
        .quad 0
        .quad 0                             # 16 commandPool       ← rempli
        .long 0, 1                          # 24 level (primaire), 28 commandBufferCount

semaphore_ci:                               # VkSemaphoreCreateInfo (24)
        .long VK_ST_SEMAPHORE_CREATE_INFO, 0
        .quad 0
        .long 0, 0

fence_ci:                                   # VkFenceCreateInfo (24)
        .long VK_ST_FENCE_CREATE_INFO, 0
        .quad 0
        .long VK_FENCE_CREATE_SIGNALED_BIT, 0

cmd_begin_info:                             # VkCommandBufferBeginInfo (32)
        .long VK_ST_COMMAND_BUFFER_BEGIN_INFO, 0
        .quad 0
        .long VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT, 0
        .quad 0

clear_value:            .float 0.0, 0.0, 0.0, 1.0   # VkClearValue (16)

render_pass_begin:                          # VkRenderPassBeginInfo (64)
        .long VK_ST_RENDER_PASS_BEGIN_INFO, 0
        .quad 0                             #  8 pNext
        .quad 0                             # 16 renderPass        ← rempli
        .quad 0                             # 24 framebuffer       ← rempli à chaque image
        .long 0, 0                          # 32 renderArea.offset
        .long 0, 0                          # 40 renderArea.extent ← rempli
        .long 1, 0                          # 48 clearValueCount
        .quad clear_value                   # 56 pClearValues

wait_stage:             .long VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT, 0

        .p2align 3
submit_info:                                # VkSubmitInfo (72)
        .long VK_ST_SUBMIT_INFO, 0
        .quad 0                             #  8 pNext
        .long 1, 0                          # 16 waitSemaphoreCount
        .quad g_sem_acquire                 # 24 pWaitSemaphores
        .quad wait_stage                    # 32 pWaitDstStageMask
        .long 1, 0                          # 40 commandBufferCount
        .quad g_cmdbuf                      # 48 pCommandBuffers
        .long 1, 0                          # 56 signalSemaphoreCount
        .quad 0                             # 64 pSignalSemaphores ← rempli à chaque image

present_info:                               # VkPresentInfoKHR (64)
        .long VK_ST_PRESENT_INFO_KHR, 0
        .quad 0                             #  8 pNext
        .long 1, 0                          # 16 waitSemaphoreCount
        .quad 0                             # 24 pWaitSemaphores   ← rempli à chaque image
        .long 1, 0                          # 32 swapchainCount
        .quad g_swapchain                   # 40 pSwapchains
        .quad g_image_index                 # 48 pImageIndices
        .quad 0                             # 56 pResults

# --- État global ----------------------------------------------------------------------------
        .p2align 3
g_instance:             .quad 0
g_surface:              .quad 0
g_phys:                 .quad 0
g_device:               .quad 0
g_queue:                .quad 0
g_swapchain:            .quad 0
g_renderpass:           .quad 0
g_cmdpool:              .quad 0
g_cmdbuf:               .quad 0
g_sem_acquire:          .quad 0
g_fence:                .quad 0
g_qfamily:              .long 0
g_image_count:          .long 0
g_image_index:          .long 0
g_extent_w:             .long 0
g_extent_h:             .long 0
g_format:               .long 0
g_images:               .space 8 * MAX_SWAPCHAIN_IMAGES
g_views:                .space 8 * MAX_SWAPCHAIN_IMAGES
g_framebuffers:         .space 8 * MAX_SWAPCHAIN_IMAGES
g_sem_render:           .space 8 * MAX_SWAPCHAIN_IMAGES

# Tampons de requêtes
phys_count:             .long 0
qf_count:               .long 0
qf_supported:           .long 0
fmt_count:              .long 0
        .p2align 3
phys_list:              .space 8 * MAX_PHYS_DEVICES
phys_props:             .space 1024             # VkPhysicalDeviceProperties (824)
qf_props:               .space 24 * MAX_QUEUE_FAMILIES
fmt_list:               .space 8 * MAX_SURFACE_FORMATS
surf_caps:              .space 64               # VkSurfaceCapabilitiesKHR (52)

        .section __TEXT,__text

# --- void vk_init(void *metal_layer) --------------------------------------------------------
        .globl _vk_init
        .p2align 4
_vk_init:
        push    rbp
        mov     rbp, rsp
        mov     [rip + metal_surface_ci + 24], rdi

        lea     rdi, [rip + instance_ci]
        xor     esi, esi
        lea     rdx, [rip + g_instance]
        call    _vkCreateInstance
        VKCHECK vkCreateInstance

        mov     rdi, [rip + g_instance]
        lea     rsi, [rip + metal_surface_ci]
        xor     edx, edx
        lea     rcx, [rip + g_surface]
        call    _vkCreateMetalSurfaceEXT
        VKCHECK vkCreateMetalSurfaceEXT

        call    pick_physical_device

        mov     eax, [rip + g_qfamily]
        mov     [rip + queue_ci + 20], eax
        mov     rdi, [rip + g_phys]
        lea     rsi, [rip + device_ci]
        xor     edx, edx
        lea     rcx, [rip + g_device]
        call    _vkCreateDevice
        VKCHECK vkCreateDevice

        mov     rdi, [rip + g_device]
        mov     esi, [rip + g_qfamily]
        xor     edx, edx
        lea     rcx, [rip + g_queue]
        call    _vkGetDeviceQueue

        call    create_swapchain
        call    create_render_pass
        call    create_framebuffers
        call    create_commands_and_sync

        pop     rbp
        ret

# --- Choix du GPU : d'abord un GPU dédié, sinon n'importe lequel qui sait afficher ----------
        .p2align 4
pick_physical_device:
        push    rbp
        mov     rbp, rsp
        push    rbx
        push    r12
        push    r15
        sub     rsp, 8

        mov     dword ptr [rip + phys_count], MAX_PHYS_DEVICES
        mov     rdi, [rip + g_instance]
        lea     rsi, [rip + phys_count]
        lea     rdx, [rip + phys_list]
        call    _vkEnumeratePhysicalDevices
        VKCHECK vkEnumeratePhysicalDevices

        mov     r15d, 1                         # passe 1 : GPU dédié exigé
.Lpass:
        xor     ebx, ebx
.Ldevice:
        cmp     ebx, [rip + phys_count]
        jae     .Lpass_done
        lea     rax, [rip + phys_list]
        mov     r12, [rax + rbx*8]

        mov     rdi, r12
        lea     rsi, [rip + phys_props]
        call    _vkGetPhysicalDeviceProperties
        test    r15d, r15d
        jz      .Lany_type
        cmp     dword ptr [rip + phys_props + 16], VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU
        jne     .Lskip
.Lany_type:
        mov     rdi, r12
        call    find_queue_family
        cmp     eax, -1
        je      .Lskip
        mov     [rip + g_qfamily], eax
        mov     [rip + g_phys], r12
        lea     rdi, [rip + fmt_gpu]
        lea     rsi, [rip + phys_props + 20]    # deviceName
        xor     eax, eax
        call    _printf
        jmp     .Lpicked
.Lskip:
        inc     ebx
        jmp     .Ldevice
.Lpass_done:
        test    r15d, r15d
        jz      .Lnone
        xor     r15d, r15d                      # passe 2 : tout type de GPU
        jmp     .Lpass
.Lnone:
        lea     rdi, [rip + msg_no_gpu]
        call    _fatal
.Lpicked:
        add     rsp, 8
        pop     r15
        pop     r12
        pop     rbx
        pop     rbp
        ret

# int find_queue_family(VkPhysicalDevice) — famille graphique qui peut présenter, ou -1.
        .p2align 4
find_queue_family:
        push    rbp
        mov     rbp, rsp
        push    rbx
        push    r12
        mov     r12, rdi

        mov     dword ptr [rip + qf_count], MAX_QUEUE_FAMILIES
        mov     rdi, r12
        lea     rsi, [rip + qf_count]
        lea     rdx, [rip + qf_props]
        call    _vkGetPhysicalDeviceQueueFamilyProperties

        xor     ebx, ebx
.Lfamily:
        cmp     ebx, [rip + qf_count]
        jae     .Lnot_found
        imul    eax, ebx, 24                    # sizeof(VkQueueFamilyProperties)
        lea     rcx, [rip + qf_props]
        test    dword ptr [rcx + rax], VK_QUEUE_GRAPHICS_BIT
        jz      .Lnext_family
        mov     rdi, r12
        mov     esi, ebx
        mov     rdx, [rip + g_surface]
        lea     rcx, [rip + qf_supported]
        call    _vkGetPhysicalDeviceSurfaceSupportKHR
        VKCHECK vkGetPhysicalDeviceSurfaceSupportKHR
        cmp     dword ptr [rip + qf_supported], 0
        je      .Lnext_family
        mov     eax, ebx
        jmp     .Lfamily_done
.Lnext_family:
        inc     ebx
        jmp     .Lfamily
.Lnot_found:
        mov     eax, -1
.Lfamily_done:
        pop     r12
        pop     rbx
        pop     rbp
        ret

# --- Swapchain et vues d'images ------------------------------------------------------------
        .p2align 4
create_swapchain:
        push    rbp
        mov     rbp, rsp
        push    rbx
        push    r12

        mov     rdi, [rip + g_phys]
        mov     rsi, [rip + g_surface]
        lea     rdx, [rip + surf_caps]
        call    _vkGetPhysicalDeviceSurfaceCapabilitiesKHR
        VKCHECK vkGetPhysicalDeviceSurfaceCapabilitiesKHR

        mov     dword ptr [rip + fmt_count], MAX_SURFACE_FORMATS
        mov     rdi, [rip + g_phys]
        mov     rsi, [rip + g_surface]
        lea     rdx, [rip + fmt_count]
        lea     rcx, [rip + fmt_list]
        call    _vkGetPhysicalDeviceSurfaceFormatsKHR
        VKCHECK vkGetPhysicalDeviceSurfaceFormatsKHR

        # Format : B8G8R8A8_SRGB / sRGB si disponible, sinon le premier proposé.
        mov     eax, [rip + fmt_list]
        mov     edx, [rip + fmt_list + 4]
        lea     r8, [rip + fmt_list]
        xor     ecx, ecx
.Lformat:
        cmp     ecx, [rip + fmt_count]
        jae     .Lformat_done
        cmp     dword ptr [r8 + rcx*8], VK_FORMAT_B8G8R8A8_SRGB
        jne     .Lformat_next
        cmp     dword ptr [r8 + rcx*8 + 4], VK_COLOR_SPACE_SRGB_NONLINEAR_KHR
        jne     .Lformat_next
        mov     eax, VK_FORMAT_B8G8R8A8_SRGB
        mov     edx, VK_COLOR_SPACE_SRGB_NONLINEAR_KHR
        jmp     .Lformat_done
.Lformat_next:
        inc     ecx
        jmp     .Lformat
.Lformat_done:
        mov     [rip + g_format], eax
        mov     [rip + swapchain_ci + 36], eax
        mov     [rip + swapchain_ci + 40], edx
        mov     [rip + image_view_ci + 36], eax
        mov     [rip + color_attachment + 4], eax

        # Taille : celle de la surface (0xFFFFFFFF = libre → 1280x720).
        mov     eax, [rip + surf_caps + 8]
        mov     edx, [rip + surf_caps + 12]
        cmp     eax, -1
        jne     1f
        mov     eax, 1280
        mov     edx, 720
1:      mov     [rip + g_extent_w], eax
        mov     [rip + g_extent_h], edx
        mov     [rip + swapchain_ci + 44], eax
        mov     [rip + swapchain_ci + 48], edx

        # Nombre d'images : min + 1, borné par le max (0 = pas de max) et par notre tableau.
        mov     eax, [rip + surf_caps]
        inc     eax
        mov     ecx, [rip + surf_caps + 4]
        test    ecx, ecx
        jz      2f
        cmp     eax, ecx
        jbe     2f
        mov     eax, ecx
2:      cmp     eax, MAX_SWAPCHAIN_IMAGES
        jbe     3f
        mov     eax, MAX_SWAPCHAIN_IMAGES
3:      mov     [rip + swapchain_ci + 32], eax

        mov     eax, [rip + surf_caps + 40]     # currentTransform
        mov     [rip + swapchain_ci + 80], eax
        mov     rax, [rip + g_surface]
        mov     [rip + swapchain_ci + 24], rax

        mov     rdi, [rip + g_device]
        lea     rsi, [rip + swapchain_ci]
        xor     edx, edx
        lea     rcx, [rip + g_swapchain]
        call    _vkCreateSwapchainKHR
        VKCHECK vkCreateSwapchainKHR

        mov     dword ptr [rip + g_image_count], MAX_SWAPCHAIN_IMAGES
        mov     rdi, [rip + g_device]
        mov     rsi, [rip + g_swapchain]
        lea     rdx, [rip + g_image_count]
        lea     rcx, [rip + g_images]
        call    _vkGetSwapchainImagesKHR
        VKCHECK vkGetSwapchainImagesKHR

        xor     ebx, ebx
.Lview:
        cmp     ebx, [rip + g_image_count]
        jae     .Lviews_done
        lea     rax, [rip + g_images]
        mov     rax, [rax + rbx*8]
        mov     [rip + image_view_ci + 24], rax
        mov     rdi, [rip + g_device]
        lea     rsi, [rip + image_view_ci]
        xor     edx, edx
        lea     rcx, [rip + g_views]
        lea     rcx, [rcx + rbx*8]
        call    _vkCreateImageView
        VKCHECK vkCreateImageView
        inc     ebx
        jmp     .Lview
.Lviews_done:
        lea     rdi, [rip + fmt_swapchain]
        mov     esi, [rip + g_extent_w]
        mov     edx, [rip + g_extent_h]
        mov     ecx, [rip + g_image_count]
        xor     eax, eax
        call    _printf

        pop     r12
        pop     rbx
        pop     rbp
        ret

# --- Render pass : une attache couleur, effacée au début, prête à présenter à la fin --------
        .p2align 4
create_render_pass:
        push    rbp
        mov     rbp, rsp
        mov     rdi, [rip + g_device]
        lea     rsi, [rip + render_pass_ci]
        xor     edx, edx
        lea     rcx, [rip + g_renderpass]
        call    _vkCreateRenderPass
        VKCHECK vkCreateRenderPass
        pop     rbp
        ret

        .p2align 4
create_framebuffers:
        push    rbp
        mov     rbp, rsp
        push    rbx
        push    r12

        mov     rax, [rip + g_renderpass]
        mov     [rip + framebuffer_ci + 24], rax
        mov     eax, [rip + g_extent_w]
        mov     [rip + framebuffer_ci + 48], eax
        mov     eax, [rip + g_extent_h]
        mov     [rip + framebuffer_ci + 52], eax

        xor     ebx, ebx
.Lfb:
        cmp     ebx, [rip + g_image_count]
        jae     .Lfb_done
        lea     rax, [rip + g_views]
        lea     rax, [rax + rbx*8]
        mov     [rip + framebuffer_ci + 40], rax
        mov     rdi, [rip + g_device]
        lea     rsi, [rip + framebuffer_ci]
        xor     edx, edx
        lea     rcx, [rip + g_framebuffers]
        lea     rcx, [rcx + rbx*8]
        call    _vkCreateFramebuffer
        VKCHECK vkCreateFramebuffer
        inc     ebx
        jmp     .Lfb
.Lfb_done:
        pop     r12
        pop     rbx
        pop     rbp
        ret

# --- Commandes et synchronisation (une image en vol) ----------------------------------------
        .p2align 4
create_commands_and_sync:
        push    rbp
        mov     rbp, rsp
        push    rbx
        push    r12

        mov     eax, [rip + g_qfamily]
        mov     [rip + cmd_pool_ci + 20], eax
        mov     rdi, [rip + g_device]
        lea     rsi, [rip + cmd_pool_ci]
        xor     edx, edx
        lea     rcx, [rip + g_cmdpool]
        call    _vkCreateCommandPool
        VKCHECK vkCreateCommandPool

        mov     rax, [rip + g_cmdpool]
        mov     [rip + cmd_alloc_info + 16], rax
        mov     rdi, [rip + g_device]
        lea     rsi, [rip + cmd_alloc_info]
        lea     rdx, [rip + g_cmdbuf]
        call    _vkAllocateCommandBuffers
        VKCHECK vkAllocateCommandBuffers

        mov     rdi, [rip + g_device]
        lea     rsi, [rip + semaphore_ci]
        xor     edx, edx
        lea     rcx, [rip + g_sem_acquire]
        call    _vkCreateSemaphore
        VKCHECK vkCreateSemaphore

        mov     rdi, [rip + g_device]
        lea     rsi, [rip + fence_ci]
        xor     edx, edx
        lea     rcx, [rip + g_fence]
        call    _vkCreateFence
        VKCHECK vkCreateFence

        # Un sémaphore « rendu terminé » par image de la swapchain.
        xor     ebx, ebx
.Lsem:
        cmp     ebx, [rip + g_image_count]
        jae     .Lsem_done
        mov     rdi, [rip + g_device]
        lea     rsi, [rip + semaphore_ci]
        xor     edx, edx
        lea     rcx, [rip + g_sem_render]
        lea     rcx, [rcx + rbx*8]
        call    _vkCreateSemaphore
        VKCHECK vkCreateSemaphore
        inc     ebx
        jmp     .Lsem
.Lsem_done:
        mov     rax, [rip + g_renderpass]
        mov     [rip + render_pass_begin + 16], rax
        mov     eax, [rip + g_extent_w]
        mov     [rip + render_pass_begin + 40], eax
        mov     eax, [rip + g_extent_h]
        mov     [rip + render_pass_begin + 44], eax

        pop     r12
        pop     rbx
        pop     rbp
        ret

# --- void vk_draw_frame(const float clear_rgba[4]) ------------------------------------------
        .globl _vk_draw_frame
        .p2align 4
_vk_draw_frame:
        push    rbp
        mov     rbp, rsp
        push    rbx
        push    r12
        mov     r12, rdi

        # Attendre que l'image précédente soit finie.
        mov     rdi, [rip + g_device]
        mov     esi, 1
        lea     rdx, [rip + g_fence]
        mov     ecx, 1                          # waitAll
        mov     r8, -1                          # pas de délai maximal
        call    _vkWaitForFences
        VKCHECK vkWaitForFences

        mov     rdi, [rip + g_device]
        mov     rsi, [rip + g_swapchain]
        mov     rdx, -1
        mov     rcx, [rip + g_sem_acquire]
        xor     r8d, r8d
        lea     r9, [rip + g_image_index]
        call    _vkAcquireNextImageKHR
        test    eax, eax
        js      .Lframe_done                    # swapchain périmée : recréation en phase 4

        mov     rdi, [rip + g_device]
        mov     esi, 1
        lea     rdx, [rip + g_fence]
        call    _vkResetFences
        VKCHECK vkResetFences

        mov     rdi, [rip + g_cmdbuf]
        xor     esi, esi
        call    _vkResetCommandBuffer
        VKCHECK vkResetCommandBuffer

        mov     rdi, [rip + g_cmdbuf]
        lea     rsi, [rip + cmd_begin_info]
        call    _vkBeginCommandBuffer
        VKCHECK vkBeginCommandBuffer

        movups  xmm0, [r12]
        movups  [rip + clear_value], xmm0
        mov     eax, [rip + g_image_index]
        lea     rcx, [rip + g_framebuffers]
        mov     rax, [rcx + rax*8]
        mov     [rip + render_pass_begin + 24], rax

        mov     rdi, [rip + g_cmdbuf]
        lea     rsi, [rip + render_pass_begin]
        xor     edx, edx                        # VK_SUBPASS_CONTENTS_INLINE
        call    _vkCmdBeginRenderPass
        mov     rdi, [rip + g_cmdbuf]
        call    _vkCmdEndRenderPass

        mov     rdi, [rip + g_cmdbuf]
        call    _vkEndCommandBuffer
        VKCHECK vkEndCommandBuffer

        mov     eax, [rip + g_image_index]
        lea     rcx, [rip + g_sem_render]
        lea     rax, [rcx + rax*8]
        mov     [rip + submit_info + 64], rax
        mov     [rip + present_info + 24], rax

        mov     rdi, [rip + g_queue]
        mov     esi, 1
        lea     rdx, [rip + submit_info]
        mov     rcx, [rip + g_fence]
        call    _vkQueueSubmit
        VKCHECK vkQueueSubmit

        mov     rdi, [rip + g_queue]
        lea     rsi, [rip + present_info]
        call    _vkQueuePresentKHR              # SUBOPTIMAL / OUT_OF_DATE ignorés jusqu'à la phase 4

.Lframe_done:
        pop     r12
        pop     rbx
        pop     rbp
        ret

# --- void vk_shutdown(void) : libère tout dans l'ordre inverse ------------------------------
        .globl _vk_shutdown
        .p2align 4
_vk_shutdown:
        push    rbp
        mov     rbp, rsp
        push    rbx
        push    r12

        mov     rdi, [rip + g_device]
        call    _vkDeviceWaitIdle

        xor     ebx, ebx
.Lfree_per_image:
        cmp     ebx, [rip + g_image_count]
        jae     .Lfree_rest
        mov     rdi, [rip + g_device]
        lea     rax, [rip + g_sem_render]
        mov     rsi, [rax + rbx*8]
        xor     edx, edx
        call    _vkDestroySemaphore
        mov     rdi, [rip + g_device]
        lea     rax, [rip + g_framebuffers]
        mov     rsi, [rax + rbx*8]
        xor     edx, edx
        call    _vkDestroyFramebuffer
        mov     rdi, [rip + g_device]
        lea     rax, [rip + g_views]
        mov     rsi, [rax + rbx*8]
        xor     edx, edx
        call    _vkDestroyImageView
        inc     ebx
        jmp     .Lfree_per_image
.Lfree_rest:
        mov     rdi, [rip + g_device]
        mov     rsi, [rip + g_sem_acquire]
        xor     edx, edx
        call    _vkDestroySemaphore
        mov     rdi, [rip + g_device]
        mov     rsi, [rip + g_fence]
        xor     edx, edx
        call    _vkDestroyFence
        mov     rdi, [rip + g_device]
        mov     rsi, [rip + g_cmdpool]
        xor     edx, edx
        call    _vkDestroyCommandPool
        mov     rdi, [rip + g_device]
        mov     rsi, [rip + g_renderpass]
        xor     edx, edx
        call    _vkDestroyRenderPass
        mov     rdi, [rip + g_device]
        mov     rsi, [rip + g_swapchain]
        xor     edx, edx
        call    _vkDestroySwapchainKHR
        mov     rdi, [rip + g_device]
        xor     esi, esi
        call    _vkDestroyDevice
        mov     rdi, [rip + g_instance]
        mov     rsi, [rip + g_surface]
        xor     edx, edx
        call    _vkDestroySurfaceKHR
        mov     rdi, [rip + g_instance]
        xor     esi, esi
        call    _vkDestroyInstance

        pop     r12
        pop     rbx
        pop     rbp
        ret
