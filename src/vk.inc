# vk.inc — constantes Vulkan recopiées de la spécification, et macros communes.

        .set VK_API_VERSION_1_3,                         0x403000

# VkStructureType
        .set VK_ST_APPLICATION_INFO,                     0
        .set VK_ST_INSTANCE_CREATE_INFO,                 1
        .set VK_ST_DEVICE_QUEUE_CREATE_INFO,             2
        .set VK_ST_DEVICE_CREATE_INFO,                   3
        .set VK_ST_SUBMIT_INFO,                          4
        .set VK_ST_FENCE_CREATE_INFO,                    8
        .set VK_ST_SEMAPHORE_CREATE_INFO,                9
        .set VK_ST_IMAGE_VIEW_CREATE_INFO,               15
        .set VK_ST_FRAMEBUFFER_CREATE_INFO,              37
        .set VK_ST_RENDER_PASS_CREATE_INFO,              38
        .set VK_ST_COMMAND_POOL_CREATE_INFO,             39
        .set VK_ST_COMMAND_BUFFER_ALLOCATE_INFO,         40
        .set VK_ST_COMMAND_BUFFER_BEGIN_INFO,            42
        .set VK_ST_RENDER_PASS_BEGIN_INFO,               43
        .set VK_ST_SWAPCHAIN_CREATE_INFO_KHR,            1000001000
        .set VK_ST_PRESENT_INFO_KHR,                     1000001001
        .set VK_ST_METAL_SURFACE_CREATE_INFO_EXT,        1000217000

# Divers
        .set VK_QUEUE_GRAPHICS_BIT,                      0x1
        .set VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU,       2
        .set VK_FORMAT_B8G8R8A8_SRGB,                    50
        .set VK_COLOR_SPACE_SRGB_NONLINEAR_KHR,          0
        .set VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT,        0x10
        .set VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR,          0x1
        .set VK_PRESENT_MODE_FIFO_KHR,                   2
        .set VK_IMAGE_VIEW_TYPE_2D,                      1
        .set VK_IMAGE_ASPECT_COLOR_BIT,                  0x1
        .set VK_SAMPLE_COUNT_1_BIT,                      1
        .set VK_ATTACHMENT_LOAD_OP_CLEAR,                1
        .set VK_ATTACHMENT_LOAD_OP_DONT_CARE,            2
        .set VK_ATTACHMENT_STORE_OP_STORE,               0
        .set VK_ATTACHMENT_STORE_OP_DONT_CARE,           1
        .set VK_IMAGE_LAYOUT_UNDEFINED,                  0
        .set VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,   2
        .set VK_IMAGE_LAYOUT_PRESENT_SRC_KHR,            1000001002
        .set VK_SUBPASS_EXTERNAL,                        0xFFFFFFFF
        .set VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT,  0x400
        .set VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT,       0x100
        .set VK_COMMAND_POOL_RESET_COMMAND_BUFFER_BIT,   0x2
        .set VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT,    0x1
        .set VK_FENCE_CREATE_SIGNALED_BIT,               0x1

# Limites internes
        .set MAX_PHYS_DEVICES,                           8
        .set MAX_QUEUE_FAMILIES,                         16
        .set MAX_SURFACE_FORMATS,                        32
        .set MAX_SWAPCHAIN_IMAGES,                       8

# VKCHECK nom : si eax (VkResult) est négatif, affiche « nom » et quitte.
# À placer juste après l'appel Vulkan ; la pile doit être alignée comme pour un call.
        .macro VKCHECK name
        test    eax, eax
        jns     .Lvkok\@
        .pushsection __TEXT,__cstring
.Lvkmsg\@:
        .asciz  "\name"
        .popsection
        lea     rdi, [rip + .Lvkmsg\@]
        mov     esi, eax
        call    _vk_fail
.Lvkok\@:
        .endm
