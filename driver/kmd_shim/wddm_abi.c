/*
 * DummyGPU WDDM 2.4 Render-Only Kernel-Mode Miniport Driver ABI Shim
 *
 * Compiled against the official Microsoft Windows Driver Kit (WDK) headers
 * (<ntddk.h>, <dispmprt.h>, <d3dkmddi.h>) and linked with the pure-Rust
 * `#![no_std]` core static library (`dummygpu_kmd.lib`) into `dummygpu_kmd.sys`.
 *
 * Keeping the WDDM DDI table and WDK struct marshaling in this thin C file
 * guarantees 100% bit-exact ABI compatibility with Microsoft's `dxgkrnl.sys`
 * while keeping all business logic, config handling, segment math, node
 * metadata, and D3DKMTEscape telemetry inside Rust (`crates/dummygpu-kmd`).
 */

#include <ntddk.h>
#include <dispmprt.h>
#include <d3dkmddi.h>

#define DUMMYGPU_POOL_TAG 'UPGD'

#define MAX_ADAPTER_NAME_CHARS 128
#define MAX_SHORT_STR_CHARS    64
#define MAX_ENGINES            5

#pragma pack(push, 8)
typedef struct _DUMMY_GPU_TELEMETRY {
    ULONGLONG MemoryFrequencyHz;
    ULONGLONG MaxMemoryFrequencyHz;
    ULONGLONG MaxMemoryFrequencyOcHz;
    ULONGLONG MemoryBandwidthBytes;
    ULONGLONG PcieBandwidthBytes;
    ULONG     FanRpm;
    ULONG     PowerTenthPct;
    ULONG     TemperatureDeciC;
    ULONG     EngineUtilizationPct[MAX_ENGINES];
    ULONG     Reserved;
} DUMMY_GPU_TELEMETRY;

typedef struct _DUMMY_GPU_CONFIG_RAW {
    WCHAR               AdapterName[MAX_ADAPTER_NAME_CHARS];
    WCHAR               ChipType[MAX_SHORT_STR_CHARS];
    WCHAR               BiosString[MAX_SHORT_STR_CHARS];
    WCHAR               DacType[MAX_SHORT_STR_CHARS];
    ULONG               VramMB;
    ULONG               SharedMB;
    ULONG               VendorId;
    ULONG               DeviceId;
    ULONG               SubSysId;
    ULONG               Revision;
    ULONG               EngineMask;
    ULONG               Reserved;
    DUMMY_GPU_TELEMETRY InitialTelemetry;
} DUMMY_GPU_CONFIG_RAW;

typedef struct _DUMMY_ENGINE_NODE_DESC {
    ULONG EngineType;
    WCHAR FriendlyName[32];
    UCHAR IsComputeOnly;
    UCHAR Reserved[3];
} DUMMY_ENGINE_NODE_DESC;
#pragma pack(pop)

/* Externs implemented in Rust (`crates/dummygpu-kmd/src/lib.rs`) */
extern SIZE_T dummygpu_adapter_size(VOID);
extern VOID   dummygpu_adapter_init(PVOID State, const DUMMY_GPU_CONFIG_RAW* Cfg);
extern VOID   dummygpu_adapter_get_segment_info(const PVOID State, ULONGLONG* OutVramBytes, ULONGLONG* OutSharedBytes);
extern ULONG  dummygpu_adapter_get_engine_count(const PVOID State);
extern LONG   dummygpu_adapter_get_node_meta(const PVOID State, ULONG NodeOrdinal, DUMMY_ENGINE_NODE_DESC* OutDesc);
extern VOID   dummygpu_adapter_get_perf_data(const PVOID State, DUMMY_GPU_TELEMETRY* OutTelemetry);
extern VOID   dummygpu_adapter_get_config(const PVOID State, DUMMY_GPU_CONFIG_RAW* OutCfg);
extern ULONGLONG dummygpu_adapter_next_fence(PVOID State);
extern LONG   dummygpu_adapter_handle_escape(PVOID State, PUCHAR Buffer, ULONG BufferSize);

typedef struct _DUMMY_KMD_CONTEXT {
    PDEVICE_OBJECT     PhysicalDeviceObject;
    DXGKRNL_INTERFACE  DxgkInterface;
    DXGK_DEVICE_INFO   DeviceInfo;
    PVOID              RustState;
} DUMMY_KMD_CONTEXT, *PDUMMY_KMD_CONTEXT;

/* ---- Portable Pool & String Helpers (Windows 10 & Windows 11 WDK) ---- */

static PVOID AllocZeroPool(BOOLEAN NonPaged, SIZE_T Bytes) {
    PVOID ptr = NULL;
#if defined(POOL_FLAG_NON_PAGED) && defined(NTDDI_WIN10_VB) && (NTDDI_VERSION >= NTDDI_WIN10_VB)
    ptr = ExAllocatePool2(
        NonPaged ? POOL_FLAG_NON_PAGED : POOL_FLAG_PAGED,
        Bytes,
        DUMMYGPU_POOL_TAG
    );
#else
#pragma warning(push)
#pragma warning(disable: 4996)
    ptr = ExAllocatePoolWithTag(
        NonPaged ? NonPagedPoolNx : PagedPool,
        Bytes,
        DUMMYGPU_POOL_TAG
    );
#pragma warning(pop)
    if (ptr) {
        RtlZeroMemory(ptr, Bytes);
    }
#endif
    return ptr;
}

static VOID CopyWStr(WCHAR* Dst, SIZE_T DstChars, PCWSTR Src) {
    if (!Dst || DstChars == 0) return;
    SIZE_T i = 0;
    if (Src) {
        while (i + 1 < DstChars && Src[i] != L'\0') {
            Dst[i] = Src[i];
            i++;
        }
    }
    Dst[i] = L'\0';
}

/* ---- Registry Helpers ---- */

static VOID ReadRegDword(HANDLE Key, PCWSTR Name, ULONG* OutValue) {
    UNICODE_STRING valueName;
    RtlInitUnicodeString(&valueName, Name);

    UCHAR buf[sizeof(KEY_VALUE_PARTIAL_INFORMATION) + sizeof(ULONG)];
    ULONG resultLen = 0;
    NTSTATUS status = ZwQueryValueKey(
        Key,
        &valueName,
        KeyValuePartialInformation,
        buf,
        sizeof(buf),
        &resultLen
    );
    if (NT_SUCCESS(status)) {
        PKEY_VALUE_PARTIAL_INFORMATION info = (PKEY_VALUE_PARTIAL_INFORMATION)buf;
        if (info->Type == REG_DWORD && info->DataLength == sizeof(ULONG)) {
            *OutValue = *(ULONG*)info->Data;
        }
    }
}

static VOID ReadRegWString(HANDLE Key, PCWSTR Name, WCHAR* OutBuf, ULONG OutChars) {
    UNICODE_STRING valueName;
    RtlInitUnicodeString(&valueName, Name);

    ULONG allocLen = sizeof(KEY_VALUE_PARTIAL_INFORMATION) + (OutChars * sizeof(WCHAR));
    PKEY_VALUE_PARTIAL_INFORMATION info = (PKEY_VALUE_PARTIAL_INFORMATION)AllocZeroPool(
        FALSE,
        allocLen
    );
    if (!info) {
        return;
    }

    ULONG resultLen = 0;
    NTSTATUS status = ZwQueryValueKey(
        Key,
        &valueName,
        KeyValuePartialInformation,
        info,
        allocLen,
        &resultLen
    );
    if (NT_SUCCESS(status) && (info->Type == REG_SZ || info->Type == REG_EXPAND_SZ) && info->DataLength >= sizeof(WCHAR)) {
        ULONG copyChars = info->DataLength / sizeof(WCHAR);
        if (copyChars >= OutChars) {
            copyChars = OutChars - 1;
        }
        RtlZeroMemory(OutBuf, OutChars * sizeof(WCHAR));
        RtlCopyMemory(OutBuf, info->Data, copyChars * sizeof(WCHAR));
        OutBuf[OutChars - 1] = L'\0';
    }

    ExFreePoolWithTag(info, DUMMYGPU_POOL_TAG);
}

static VOID WriteVideoHardwareInfo(
    PUNICODE_STRING DeviceRegistryPath,
    const DUMMY_GPU_CONFIG_RAW* Cfg,
    ULONGLONG VramBytes
) {
    OBJECT_ATTRIBUTES oa;
    HANDLE hKey = NULL;
    InitializeObjectAttributes(&oa, DeviceRegistryPath, OBJ_CASE_INSENSITIVE | OBJ_KERNEL_HANDLE, NULL, NULL);

    if (!NT_SUCCESS(ZwOpenKey(&hKey, KEY_SET_VALUE, &oa))) {
        return;
    }

    struct {
        PCWSTR ValueName;
        PCWSTR Data;
    } strings[] = {
        { L"HardwareInformation.AdapterString", Cfg->AdapterName },
        { L"HardwareInformation.ChipType",      Cfg->ChipType },
        { L"HardwareInformation.BiosString",    Cfg->BiosString },
        { L"HardwareInformation.DacType",       Cfg->DacType },
    };

    for (ULONG i = 0; i < ARRAYSIZE(strings); ++i) {
        UNICODE_STRING valName;
        RtlInitUnicodeString(&valName, strings[i].ValueName);
        SIZE_T lenChars = wcslen(strings[i].Data) + 1;
        ZwSetValueKey(
            hKey,
            &valName,
            0,
            REG_BINARY,
            (PVOID)strings[i].Data,
            (ULONG)(lenChars * sizeof(WCHAR))
        );
    }

    UNICODE_STRING memValName;
    RtlInitUnicodeString(&memValName, L"HardwareInformation.qwMemorySize");
    ZwSetValueKey(hKey, &memValName, 0, REG_QWORD, (PVOID)&VramBytes, sizeof(ULONGLONG));

    ZwClose(hKey);
}

static VOID LoadConfigFromDeviceKey(PDEVICE_OBJECT Pdo, DUMMY_GPU_CONFIG_RAW* Cfg) {
    HANDLE hDevKey = NULL;
    NTSTATUS status = IoOpenDeviceRegistryKey(Pdo, PLUGPLAY_REGKEY_DEVICE, KEY_READ, &hDevKey);
    if (!NT_SUCCESS(status) || !hDevKey) {
        return;
    }

    ReadRegWString(hDevKey, L"DummyGpuName",       Cfg->AdapterName, MAX_ADAPTER_NAME_CHARS);
    ReadRegWString(hDevKey, L"DummyGpuChipType",   Cfg->ChipType,    MAX_SHORT_STR_CHARS);
    ReadRegWString(hDevKey, L"DummyGpuBiosString", Cfg->BiosString,  MAX_SHORT_STR_CHARS);
    ReadRegWString(hDevKey, L"DummyGpuDacType",    Cfg->DacType,     MAX_SHORT_STR_CHARS);

    ReadRegDword(hDevKey, L"DummyGpuVramMB",        &Cfg->VramMB);
    ReadRegDword(hDevKey, L"DummyGpuSharedMB",      &Cfg->SharedMB);
    ReadRegDword(hDevKey, L"DummyGpuVendorId",      &Cfg->VendorId);
    ReadRegDword(hDevKey, L"DummyGpuDeviceId",      &Cfg->DeviceId);
    ReadRegDword(hDevKey, L"DummyGpuSubSysId",      &Cfg->SubSysId);
    ReadRegDword(hDevKey, L"DummyGpuRevision",      &Cfg->Revision);
    ReadRegDword(hDevKey, L"DummyGpuEngineMask",    &Cfg->EngineMask);
    ReadRegDword(hDevKey, L"DummyGpuTempDeciC",     &Cfg->InitialTelemetry.TemperatureDeciC);
    ReadRegDword(hDevKey, L"DummyGpuFanRpm",        &Cfg->InitialTelemetry.FanRpm);
    ReadRegDword(hDevKey, L"DummyGpuPowerTenthPct", &Cfg->InitialTelemetry.PowerTenthPct);

    ULONG memFreqMHz = 0;
    ReadRegDword(hDevKey, L"DummyGpuMemFreqMHz", &memFreqMHz);
    if (memFreqMHz > 0) {
        Cfg->InitialTelemetry.MemoryFrequencyHz = (ULONGLONG)memFreqMHz * 1000000ULL;
    }

    ULONG maxMemFreqMHz = 0;
    ReadRegDword(hDevKey, L"DummyGpuMaxMemFreqMHz", &maxMemFreqMHz);
    if (maxMemFreqMHz > 0) {
        Cfg->InitialTelemetry.MaxMemoryFrequencyHz = (ULONGLONG)maxMemFreqMHz * 1000000ULL;
        Cfg->InitialTelemetry.MaxMemoryFrequencyOcHz = (ULONGLONG)(maxMemFreqMHz + 200) * 1000000ULL;
    }

    ZwClose(hDevKey);
}

/* ---- WDDM Lifecycle Callbacks ---- */

static NTSTATUS APIENTRY DummyAddDevice(
    IN_CONST_PDEVICE_OBJECT PhysicalDeviceObject,
    OUT_PPVOID MiniportDeviceContext
) {
    if (!PhysicalDeviceObject || !MiniportDeviceContext) {
        return STATUS_INVALID_PARAMETER;
    }

    PDUMMY_KMD_CONTEXT ctx = (PDUMMY_KMD_CONTEXT)AllocZeroPool(
        TRUE,
        sizeof(DUMMY_KMD_CONTEXT)
    );
    if (!ctx) {
        return STATUS_NO_MEMORY;
    }

    SIZE_T rustSize = dummygpu_adapter_size();
    ctx->RustState = AllocZeroPool(TRUE, rustSize);
    if (!ctx->RustState) {
        ExFreePoolWithTag(ctx, DUMMYGPU_POOL_TAG);
        return STATUS_NO_MEMORY;
    }

    ctx->PhysicalDeviceObject = PhysicalDeviceObject;
    dummygpu_adapter_init(ctx->RustState, NULL);

    *MiniportDeviceContext = ctx;
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyStartDevice(
    IN_CONST_PVOID MiniportDeviceContext,
    IN_PDXGK_START_INFO DxgkStartInfo,
    IN_PDXGKRNL_INTERFACE DxgkInterface,
    OUT_PULONG NumberOfVideoPresentSources,
    OUT_PULONG NumberOfChildren
) {
    UNREFERENCED_PARAMETER(DxgkStartInfo);

    PDUMMY_KMD_CONTEXT ctx = (PDUMMY_KMD_CONTEXT)MiniportDeviceContext;
    if (!ctx || !DxgkInterface || !NumberOfVideoPresentSources || !NumberOfChildren) {
        return STATUS_INVALID_PARAMETER;
    }

    ctx->DxgkInterface = *DxgkInterface;
    RtlZeroMemory(&ctx->DeviceInfo, sizeof(ctx->DeviceInfo));
    NTSTATUS status = ctx->DxgkInterface.DxgkCbGetDeviceInformation(
        ctx->DxgkInterface.DeviceHandle,
        &ctx->DeviceInfo
    );
    if (!NT_SUCCESS(status)) {
        return status;
    }

    /* Seed defaults from Rust, then override with per-device PnP registry values */
    DUMMY_GPU_CONFIG_RAW cfg;
    dummygpu_adapter_get_config(ctx->RustState, &cfg);
    LoadConfigFromDeviceKey(ctx->PhysicalDeviceObject, &cfg);
    dummygpu_adapter_init(ctx->RustState, &cfg);

    ULONGLONG vramBytes = 0, sharedBytes = 0;
    dummygpu_adapter_get_segment_info(ctx->RustState, &vramBytes, &sharedBytes);

    if (ctx->DeviceInfo.DeviceRegistryPath) {
        WriteVideoHardwareInfo(ctx->DeviceInfo.DeviceRegistryPath, &cfg, vramBytes);
    }

    /* Render-Only WDDM 2.4 adapter: 0 display sources, 0 monitor children */
    *NumberOfVideoPresentSources = 0;
    *NumberOfChildren = 0;
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyStopDevice(IN_CONST_PVOID MiniportDeviceContext) {
    UNREFERENCED_PARAMETER(MiniportDeviceContext);
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyRemoveDevice(IN_CONST_PVOID MiniportDeviceContext) {
    PDUMMY_KMD_CONTEXT ctx = (PDUMMY_KMD_CONTEXT)MiniportDeviceContext;
    if (ctx) {
        if (ctx->RustState) {
            ExFreePoolWithTag(ctx->RustState, DUMMYGPU_POOL_TAG);
            ctx->RustState = NULL;
        }
        ExFreePoolWithTag(ctx, DUMMYGPU_POOL_TAG);
    }
    return STATUS_SUCCESS;
}

static VOID APIENTRY DummyUnload(VOID) {}

static NTSTATUS APIENTRY DummyDispatchIoRequest(
    IN_CONST_PVOID MiniportDeviceContext,
    IN_ULONG VidPnSourceId,
    IN_PVIDEO_REQUEST_PACKET VideoRequestPacket
) {
    UNREFERENCED_PARAMETER(MiniportDeviceContext);
    UNREFERENCED_PARAMETER(VidPnSourceId);
    UNREFERENCED_PARAMETER(VideoRequestPacket);
    return STATUS_NOT_SUPPORTED;
}

static BOOLEAN APIENTRY DummyInterruptRoutine(
    IN_CONST_PVOID MiniportDeviceContext,
    IN_ULONG MessageNumber
) {
    UNREFERENCED_PARAMETER(MiniportDeviceContext);
    UNREFERENCED_PARAMETER(MessageNumber);
    return FALSE;
}

static VOID APIENTRY DummyDpcRoutine(IN_CONST_PVOID MiniportDeviceContext) {
    UNREFERENCED_PARAMETER(MiniportDeviceContext);
}

static NTSTATUS APIENTRY DummyQueryChildRelations(
    IN_CONST_PVOID MiniportDeviceContext,
    INOUT_PDXGK_CHILD_DESCRIPTOR ChildRelations,
    IN_ULONG ChildRelationsSize
) {
    UNREFERENCED_PARAMETER(MiniportDeviceContext);
    UNREFERENCED_PARAMETER(ChildRelations);
    UNREFERENCED_PARAMETER(ChildRelationsSize);
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyQueryChildStatus(
    IN_CONST_PVOID MiniportDeviceContext,
    INOUT_PDXGK_CHILD_STATUS ChildStatus,
    IN_BOOLEAN NonDestructiveOnly
) {
    UNREFERENCED_PARAMETER(MiniportDeviceContext);
    UNREFERENCED_PARAMETER(ChildStatus);
    UNREFERENCED_PARAMETER(NonDestructiveOnly);
    return STATUS_NOT_SUPPORTED;
}

static NTSTATUS APIENTRY DummyQueryDeviceDescriptor(
    IN_CONST_PVOID MiniportDeviceContext,
    IN_ULONG ChildUid,
    INOUT_PDXGK_DEVICE_DESCRIPTOR DeviceDescriptor
) {
    UNREFERENCED_PARAMETER(MiniportDeviceContext);
    UNREFERENCED_PARAMETER(ChildUid);
    UNREFERENCED_PARAMETER(DeviceDescriptor);
    return STATUS_NOT_SUPPORTED;
}

static NTSTATUS APIENTRY DummySetPowerState(
    IN_CONST_PVOID MiniportDeviceContext,
    IN_ULONG DeviceUid,
    IN_DEVICE_POWER_STATE DevicePowerState,
    IN_POWER_ACTION ActionType
) {
    UNREFERENCED_PARAMETER(MiniportDeviceContext);
    UNREFERENCED_PARAMETER(DeviceUid);
    UNREFERENCED_PARAMETER(DevicePowerState);
    UNREFERENCED_PARAMETER(ActionType);
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyNotifyAcpiEvent(
    IN_CONST_PVOID MiniportDeviceContext,
    IN_DXGK_EVENT_TYPE EventType,
    IN_ULONG Event,
    IN_PVOID Argument,
    OUT_PULONG AcpiFlags
) {
    UNREFERENCED_PARAMETER(MiniportDeviceContext);
    UNREFERENCED_PARAMETER(EventType);
    UNREFERENCED_PARAMETER(Event);
    UNREFERENCED_PARAMETER(Argument);
    if (AcpiFlags) {
        *AcpiFlags = 0;
    }
    return STATUS_SUCCESS;
}

static VOID APIENTRY DummyResetDevice(IN_CONST_PVOID MiniportDeviceContext) {
    UNREFERENCED_PARAMETER(MiniportDeviceContext);
}

static NTSTATUS APIENTRY DummyQueryInterface(
    IN_CONST_PVOID MiniportDeviceContext,
    IN_PQUERY_INTERFACE QueryInterface
) {
    UNREFERENCED_PARAMETER(MiniportDeviceContext);
    UNREFERENCED_PARAMETER(QueryInterface);
    return STATUS_NOT_SUPPORTED;
}

static VOID APIENTRY DummyControlEtwLogging(
    IN_BOOLEAN Enable,
    IN_ULONG Flags,
    IN_UCHAR Level
) {
    UNREFERENCED_PARAMETER(Enable);
    UNREFERENCED_PARAMETER(Flags);
    UNREFERENCED_PARAMETER(Level);
}

/* ---- Adapter Info & WDDM 2.4 Telemetry ---- */

static NTSTATUS APIENTRY DummyQueryAdapterInfo(
    IN_CONST_HANDLE hAdapter,
    IN_CONST_PDXGKARG_QUERYADAPTERINFO pQueryAdapterInfo
) {
    PDUMMY_KMD_CONTEXT ctx = (PDUMMY_KMD_CONTEXT)hAdapter;
    if (!ctx || !pQueryAdapterInfo) {
        return STATUS_INVALID_PARAMETER;
    }

    switch (pQueryAdapterInfo->Type) {
        case DXGKQAITYPE_UMDRIVERPRIVATE: {
            if (pQueryAdapterInfo->OutputDataSize >= sizeof(DUMMY_GPU_CONFIG_RAW)) {
                dummygpu_adapter_get_config(
                    ctx->RustState,
                    (DUMMY_GPU_CONFIG_RAW*)pQueryAdapterInfo->pOutputData
                );
            } else if (pQueryAdapterInfo->pOutputData && pQueryAdapterInfo->OutputDataSize > 0) {
                RtlZeroMemory(pQueryAdapterInfo->pOutputData, pQueryAdapterInfo->OutputDataSize);
            }
            return STATUS_SUCCESS;
        }

        case DXGKQAITYPE_DRIVERCAPS: {
            if (pQueryAdapterInfo->OutputDataSize < sizeof(DXGK_DRIVERCAPS)) {
                return STATUS_BUFFER_TOO_SMALL;
            }
            DXGK_DRIVERCAPS* caps = (DXGK_DRIVERCAPS*)pQueryAdapterInfo->pOutputData;
            RtlZeroMemory(caps, sizeof(DXGK_DRIVERCAPS));

            caps->HighestAcceptableAddress.QuadPart = 0xFFFFFFFFFFFFFFFFULL;
            caps->MaxAllocationListSlotId = 64;
            caps->ApertureSegmentCommitLimit = 0;
            caps->MaxPointerWidth = 0;
            caps->MaxPointerHeight = 0;
            caps->WDDMVersion = DXGKDDI_WDDMv2_4;

            caps->SchedulingCaps.MultiEngineAware = 1;
            caps->SchedulingCaps.VSyncPowerSaveAware = 0;
            caps->SchedulingCaps.CancelCommandAware = 1;

            caps->MemoryManagementCaps.PagingNode = 0;
            caps->MemoryManagementCaps.VirtualAddressingSupported = 1;
            caps->MemoryManagementCaps.GpuMmuSupported = 1;
            caps->MemoryManagementCaps.IoMmuSupported = 0;

            caps->GpuEngineTopology.NbAsymetricProcessingNodes =
                dummygpu_adapter_get_engine_count(ctx->RustState);

            caps->MiscCaps.SupportNonVGA = 1;
            return STATUS_SUCCESS;
        }

        case DXGKQAITYPE_QUERYSEGMENT4: {
            if (pQueryAdapterInfo->OutputDataSize < sizeof(DXGK_QUERYSEGMENTOUT4)) {
                return STATUS_BUFFER_TOO_SMALL;
            }
            DXGK_QUERYSEGMENTOUT4* out4 = (DXGK_QUERYSEGMENTOUT4*)pQueryAdapterInfo->pOutputData;
            out4->NbSegment = 2;
            out4->PagingBufferSegmentId = 2;
            out4->PagingBufferSize = 64 * 1024;
            out4->PagingBufferPrivateDataSize = 64;
            out4->SegmentDescriptorStride = sizeof(DXGK_SEGMENTDESCRIPTOR4);

            if (out4->pSegmentDescriptor) {
                ULONGLONG vramBytes = 0, sharedBytes = 0;
                dummygpu_adapter_get_segment_info(ctx->RustState, &vramBytes, &sharedBytes);

                DXGK_SEGMENTDESCRIPTOR4* segs = (DXGK_SEGMENTDESCRIPTOR4*)out4->pSegmentDescriptor;
                RtlZeroMemory(segs, sizeof(DXGK_SEGMENTDESCRIPTOR4) * 2);

                /* Segment 1 (index 0): Dedicated Virtual VRAM */
                segs[0].Flags.Value = 0;
                segs[0].Flags.CpuVisible = 0;
                segs[0].BaseAddress.QuadPart = 0x100000000ULL;
                segs[0].Size = (SIZE_T)vramBytes;
                segs[0].CommitLimit = (SIZE_T)vramBytes;

                /* Segment 2 (index 1): Shared System Memory Aperture */
                segs[1].Flags.Value = 0;
                segs[1].Flags.Aperture = 1;
                segs[1].Flags.CpuVisible = 1;
                segs[1].BaseAddress.QuadPart = 0;
                segs[1].Size = (SIZE_T)sharedBytes;
                segs[1].CommitLimit = (SIZE_T)sharedBytes;
            }
            return STATUS_SUCCESS;
        }

        case DXGKQAITYPE_GPUMMUCAPS: {
            if (pQueryAdapterInfo->OutputDataSize < sizeof(DXGK_GPUMMUCAPS)) {
                return STATUS_BUFFER_TOO_SMALL;
            }
            DXGK_GPUMMUCAPS* mmu = (DXGK_GPUMMUCAPS*)pQueryAdapterInfo->pOutputData;
            RtlZeroMemory(mmu, sizeof(DXGK_GPUMMUCAPS));
            mmu->VirtualAddressBitCount = 40;
            mmu->PageTableLevelCount = 3;
            mmu->PageTableUpdateMode = DXGK_PAGETABLEUPDATE_CPU_VIRTUAL;
            mmu->ReadOnlyMemorySupported = 1;
            mmu->NoExecuteMemorySupported = 1;
            mmu->ZeroInPteSupported = 1;
            return STATUS_SUCCESS;
        }

        case DXGKQAITYPE_PAGETABLELEVELDESC: {
            if (pQueryAdapterInfo->OutputDataSize < sizeof(DXGK_PAGE_TABLE_LEVEL_DESC)) {
                return STATUS_BUFFER_TOO_SMALL;
            }
            DXGK_PAGE_TABLE_LEVEL_DESC* desc = (DXGK_PAGE_TABLE_LEVEL_DESC*)pQueryAdapterInfo->pOutputData;
            RtlZeroMemory(desc, sizeof(DXGK_PAGE_TABLE_LEVEL_DESC));
            desc->PageTableIndexBitCount = 9;
            desc->PageTableSegmentId = 2;
            desc->PagingProcessPageTableSegmentId = 2;
            desc->PageTableSizeInBytes = 4096;
            desc->PageTableAlignmentInBytes = 4096;
            return STATUS_SUCCESS;
        }

#if (DXGKDDI_INTERFACE_VERSION >= DXGKDDI_INTERFACE_VERSION_WDDM2_4)
        case DXGKQAITYPE_ADAPTERPERFDATA: {
            if (pQueryAdapterInfo->OutputDataSize < sizeof(DXGK_ADAPTER_PERFDATA)) {
                return STATUS_BUFFER_TOO_SMALL;
            }
            DUMMY_GPU_TELEMETRY t;
            dummygpu_adapter_get_perf_data(ctx->RustState, &t);

            DXGK_ADAPTER_PERFDATA* perf = (DXGK_ADAPTER_PERFDATA*)pQueryAdapterInfo->pOutputData;
            RtlZeroMemory(perf, sizeof(DXGK_ADAPTER_PERFDATA));
            perf->MemoryFrequency = t.MemoryFrequencyHz;
            perf->MaxMemoryFrequency = t.MaxMemoryFrequencyHz;
            perf->MaxMemoryFrequencyOC = t.MaxMemoryFrequencyOcHz;
            perf->MemoryBandwidth = t.MemoryBandwidthBytes;
            perf->PCIEBandwidth = t.PcieBandwidthBytes;
            perf->FanRPM = t.FanRpm;
            perf->Power = t.PowerTenthPct;
            perf->Temperature = t.TemperatureDeciC;
            perf->PowerStateOverride = 0;
            return STATUS_SUCCESS;
        }

        case DXGKQAITYPE_ADAPTERPERFDATACAPS: {
            if (pQueryAdapterInfo->OutputDataSize < sizeof(DXGK_ADAPTER_PERFDATACAPS)) {
                return STATUS_BUFFER_TOO_SMALL;
            }
            DXGK_ADAPTER_PERFDATACAPS* pc = (DXGK_ADAPTER_PERFDATACAPS*)pQueryAdapterInfo->pOutputData;
            RtlZeroMemory(pc, sizeof(DXGK_ADAPTER_PERFDATACAPS));
            pc->MaxMemoryBandwidth = 1008ULL * 1024ULL * 1024ULL * 1024ULL;
            pc->MaxPCIEBandwidth = 32ULL * 1024ULL * 1024ULL * 1024ULL;
            pc->MaxFanRPM = 4500;
            pc->TemperatureMax = 1050;     /* 105.0 C */
            pc->TemperatureWarning = 900;  /* 90.0 C */
            return STATUS_SUCCESS;
        }

        case DXGKQAITYPE_GPUVERSION: {
            if (pQueryAdapterInfo->OutputDataSize < sizeof(DXGK_GPUVERSION)) {
                return STATUS_BUFFER_TOO_SMALL;
            }
            DXGK_GPUVERSION* gv = (DXGK_GPUVERSION*)pQueryAdapterInfo->pOutputData;
            RtlZeroMemory(gv, sizeof(DXGK_GPUVERSION));
            CopyWStr(gv->BiosVersion, ARRAYSIZE(gv->BiosVersion), L"DummyGPU vBIOS 1.0");
            CopyWStr(gv->GpuArchitecture, ARRAYSIZE(gv->GpuArchitecture), L"DummyGPU WDDM 2.4");
            return STATUS_SUCCESS;
        }
#endif

        case DXGKQAITYPE_PHYSICALADAPTERCAPS: {
            if (pQueryAdapterInfo->OutputDataSize < sizeof(DXGK_PHYSICALADAPTERCAPS)) {
                return STATUS_BUFFER_TOO_SMALL;
            }
            DXGK_PHYSICALADAPTERCAPS* pac =
                (DXGK_PHYSICALADAPTERCAPS*)pQueryAdapterInfo->pOutputData;
            RtlZeroMemory(pac, sizeof(DXGK_PHYSICALADAPTERCAPS));
            pac->NumExecutionNodes = (WORD)dummygpu_adapter_get_engine_count(ctx->RustState);
            pac->PagingNodeIndex = 0;
            pac->Flags.GpuMmuSupported = 1;
            pac->Flags.IoMmuSupported = 0;
            return STATUS_SUCCESS;
        }

        default:
            return STATUS_NOT_SUPPORTED;
    }
}

static NTSTATUS APIENTRY DummyGetNodeMetadata(
    IN_CONST_HANDLE hAdapter,
    UINT NodeOrdinal,
    OUT_PDXGK_NODEMETADATA pNodeMetadata
) {
    PDUMMY_KMD_CONTEXT ctx = (PDUMMY_KMD_CONTEXT)hAdapter;
    if (!ctx || !pNodeMetadata) {
        return STATUS_INVALID_PARAMETER;
    }

    DUMMY_ENGINE_NODE_DESC desc;
    if (dummygpu_adapter_get_node_meta(ctx->RustState, NodeOrdinal, &desc) != 0) {
        return STATUS_INVALID_PARAMETER;
    }

    RtlZeroMemory(pNodeMetadata, sizeof(DXGK_NODEMETADATA));
    pNodeMetadata->EngineType = (DXGK_ENGINE_TYPE)desc.EngineType;
    RtlCopyMemory(
        pNodeMetadata->FriendlyName,
        desc.FriendlyName,
        min(sizeof(pNodeMetadata->FriendlyName), sizeof(desc.FriendlyName))
    );
    pNodeMetadata->Flags.Value = 0;
    return STATUS_SUCCESS;
}

/* ---- Render / Allocation / Scheduling Stubs ---- */

static NTSTATUS APIENTRY DummyCreateDevice(
    IN_CONST_HANDLE hAdapter,
    INOUT_PDXGKARG_CREATEDEVICE pCreateDevice
) {
    if (!hAdapter || !pCreateDevice) return STATUS_INVALID_PARAMETER;
    pCreateDevice->hDevice = (HANDLE)0xD001;
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyDestroyDevice(IN_CONST_HANDLE hDevice) {
    UNREFERENCED_PARAMETER(hDevice);
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyCreateContext(
    IN_CONST_HANDLE hDevice,
    INOUT_PDXGKARG_CREATECONTEXT pCreateContext
) {
    UNREFERENCED_PARAMETER(hDevice);
    if (!pCreateContext) return STATUS_INVALID_PARAMETER;
    pCreateContext->hContext = (HANDLE)0xC001;
    pCreateContext->ContextInfo.DmaBufferSize = 4096;
    pCreateContext->ContextInfo.DmaBufferSegmentSet = 0;
    pCreateContext->ContextInfo.DmaBufferPrivateDataSize = 64;
    pCreateContext->ContextInfo.AllocationListSize = 16;
    pCreateContext->ContextInfo.PatchLocationListSize = 16;
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyDestroyContext(IN_CONST_HANDLE hContext) {
    UNREFERENCED_PARAMETER(hContext);
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyCreateProcess(
    IN_CONST_HANDLE hAdapter,
    INOUT_PDXGKARG_CREATEPROCESS pArgs
) {
    UNREFERENCED_PARAMETER(hAdapter);
    if (pArgs) {
        pArgs->hKmdProcess = (HANDLE)0xP001;
    }
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyDestroyProcess(
    IN_CONST_HANDLE hAdapter,
    IN_CONST_HANDLE hKmdProcess
) {
    UNREFERENCED_PARAMETER(hAdapter);
    UNREFERENCED_PARAMETER(hKmdProcess);
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyCreateAllocation(
    IN_CONST_HANDLE hAdapter,
    INOUT_PDXGKARG_CREATEALLOCATION pCreateAllocation
) {
    UNREFERENCED_PARAMETER(hAdapter);
    if (!pCreateAllocation) return STATUS_INVALID_PARAMETER;
    for (UINT i = 0; i < pCreateAllocation->NumAllocations; ++i) {
        DXGK_ALLOCATIONINFO* info = &pCreateAllocation->pAllocationInfo[i];
        info->hAllocation = (HANDLE)(ULONG_PTR)(0xA000 + i + 1);
        info->Alignment = 4096;
        info->Size = info->Size ? info->Size : 4096;
        info->SupportedReadSegmentSet = 0x3;
        info->SupportedWriteSegmentSet = 0x3;
        info->PreferredSegment.Value = 0;
        info->PreferredSegment.SegmentId0 = 1;
        info->PreferredSegment.Direction0 = 0;
    }
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyDestroyAllocation(
    IN_CONST_HANDLE hAdapter,
    IN_CONST_PDXGKARG_DESTROYALLOCATION pDestroyAllocation
) {
    UNREFERENCED_PARAMETER(hAdapter);
    UNREFERENCED_PARAMETER(pDestroyAllocation);
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyDescribeAllocation(
    IN_CONST_HANDLE hAdapter,
    INOUT_PDXGKARG_DESCRIBEALLOCATION pDescribeAllocation
) {
    UNREFERENCED_PARAMETER(hAdapter);
    if (!pDescribeAllocation) return STATUS_INVALID_PARAMETER;
    pDescribeAllocation->Width = 64;
    pDescribeAllocation->Height = 64;
    pDescribeAllocation->Format = D3DDDIFMT_A8R8G8B8;
    pDescribeAllocation->MultisampleMethod.NumSamples = 1;
    pDescribeAllocation->RefreshRate.Numerator = 60;
    pDescribeAllocation->RefreshRate.Denominator = 1;
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyGetStandardAllocationDriverData(
    IN_CONST_HANDLE hAdapter,
    INOUT_PDXGKARG_GETSTANDARDALLOCATIONDRIVERDATA pData
) {
    UNREFERENCED_PARAMETER(hAdapter);
    if (!pData) return STATUS_INVALID_PARAMETER;
    pData->AllocationPrivateDriverDataSize = 0;
    pData->ResourcePrivateDriverDataSize = 0;
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyAcquireSwizzlingRange(
    IN_CONST_HANDLE hAdapter,
    INOUT_PDXGKARG_ACQUIRESWIZZLINGRANGE pArgs
) {
    UNREFERENCED_PARAMETER(hAdapter);
    UNREFERENCED_PARAMETER(pArgs);
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyReleaseSwizzlingRange(
    IN_CONST_HANDLE hAdapter,
    IN_CONST_PDXGKARG_RELEASESWIZZLINGRANGE pArgs
) {
    UNREFERENCED_PARAMETER(hAdapter);
    UNREFERENCED_PARAMETER(pArgs);
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyOpenAllocation(
    IN_CONST_HANDLE hDevice,
    IN_CONST_PDXGKARG_OPENALLOCATION pOpenAllocation
) {
    UNREFERENCED_PARAMETER(hDevice);
    if (!pOpenAllocation) return STATUS_INVALID_PARAMETER;
    for (UINT i = 0; i < pOpenAllocation->NumAllocations; ++i) {
        pOpenAllocation->pOpenAllocation[i].hDeviceSpecificAllocation =
            pOpenAllocation->pOpenAllocation[i].hAllocation;
    }
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyCloseAllocation(
    IN_CONST_HANDLE hDevice,
    IN_CONST_PDXGKARG_CLOSEALLOCATION pCloseAllocation
) {
    UNREFERENCED_PARAMETER(hDevice);
    UNREFERENCED_PARAMETER(pCloseAllocation);
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyBuildPagingBuffer(
    IN_CONST_HANDLE hAdapter,
    IN_PDXGKARG_BUILDPAGINGBUFFER pBuildPagingBuffer
) {
    UNREFERENCED_PARAMETER(hAdapter);
    UNREFERENCED_PARAMETER(pBuildPagingBuffer);
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyPatch(
    IN_CONST_HANDLE hAdapter,
    IN_CONST_PDXGKARG_PATCH pPatch
) {
    UNREFERENCED_PARAMETER(hAdapter);
    UNREFERENCED_PARAMETER(pPatch);
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummySubmitCommand(
    IN_CONST_HANDLE hAdapter,
    IN_CONST_PDXGKARG_SUBMITCOMMAND pSubmitCommand
) {
    PDUMMY_KMD_CONTEXT ctx = (PDUMMY_KMD_CONTEXT)hAdapter;
    if (ctx && pSubmitCommand) {
        dummygpu_adapter_next_fence(ctx->RustState);
        DXGKARGCB_NOTIFY_INTERRUPT_DATA notify;
        RtlZeroMemory(&notify, sizeof(notify));
        notify.InterruptType = DXGK_INTERRUPT_DMA_COMPLETED;
        notify.DmaCompleted.SubmissionFenceId = pSubmitCommand->SubmissionFenceId;
        notify.DmaCompleted.NodeOrdinal = pSubmitCommand->NodeOrdinal;
        notify.DmaCompleted.EngineOrdinal = pSubmitCommand->EngineOrdinal;
        ctx->DxgkInterface.DxgkCbNotifyInterrupt(ctx->DxgkInterface.DeviceHandle, &notify);
        ctx->DxgkInterface.DxgkCbQueueDpc(ctx->DxgkInterface.DeviceHandle);
    }
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummySubmitCommandVirtual(
    IN_CONST_HANDLE hAdapter,
    IN_CONST_PDXGKARG_SUBMITCOMMANDVIRTUAL pSubmitCommand
) {
    PDUMMY_KMD_CONTEXT ctx = (PDUMMY_KMD_CONTEXT)hAdapter;
    if (ctx && pSubmitCommand) {
        dummygpu_adapter_next_fence(ctx->RustState);
        DXGKARGCB_NOTIFY_INTERRUPT_DATA notify;
        RtlZeroMemory(&notify, sizeof(notify));
        notify.InterruptType = DXGK_INTERRUPT_DMA_COMPLETED;
        notify.DmaCompleted.SubmissionFenceId = pSubmitCommand->SubmissionFenceId;
        notify.DmaCompleted.NodeOrdinal = pSubmitCommand->NodeOrdinal;
        notify.DmaCompleted.EngineOrdinal = pSubmitCommand->EngineOrdinal;
        ctx->DxgkInterface.DxgkCbNotifyInterrupt(ctx->DxgkInterface.DeviceHandle, &notify);
        ctx->DxgkInterface.DxgkCbQueueDpc(ctx->DxgkInterface.DeviceHandle);
    }
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyPreemptCommand(
    IN_CONST_HANDLE hAdapter,
    IN_CONST_PDXGKARG_PREEMPTCOMMAND pPreemptCommand
) {
    PDUMMY_KMD_CONTEXT ctx = (PDUMMY_KMD_CONTEXT)hAdapter;
    if (ctx && pPreemptCommand) {
        DXGKARGCB_NOTIFY_INTERRUPT_DATA notify;
        RtlZeroMemory(&notify, sizeof(notify));
        notify.InterruptType = DXGK_INTERRUPT_DMA_PREEMPTED;
        notify.DmaPreempted.PreemptionFenceId = pPreemptCommand->PreemptionFenceId;
        notify.DmaPreempted.NodeOrdinal = pPreemptCommand->NodeOrdinal;
        notify.DmaPreempted.EngineOrdinal = pPreemptCommand->EngineOrdinal;
        ctx->DxgkInterface.DxgkCbNotifyInterrupt(ctx->DxgkInterface.DeviceHandle, &notify);
        ctx->DxgkInterface.DxgkCbQueueDpc(ctx->DxgkInterface.DeviceHandle);
    }
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyQueryCurrentFence(
    IN_CONST_HANDLE hAdapter,
    INOUT_PDXGKARG_QUERYCURRENTFENCE pCurrentFence
) {
    UNREFERENCED_PARAMETER(hAdapter);
    if (pCurrentFence) {
        pCurrentFence->CurrentFence = 0;
    }
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyResetFromTimeout(IN_CONST_HANDLE hAdapter) {
    UNREFERENCED_PARAMETER(hAdapter);
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyRestartFromTimeout(IN_CONST_HANDLE hAdapter) {
    UNREFERENCED_PARAMETER(hAdapter);
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyCollectDbgInfo(
    IN_CONST_HANDLE hAdapter,
    IN_CONST_PDXGKARG_COLLECTDBGINFO pCollectDbgInfo
) {
    UNREFERENCED_PARAMETER(hAdapter);
    UNREFERENCED_PARAMETER(pCollectDbgInfo);
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyRender(
    IN_CONST_HANDLE hContext,
    INOUT_PDXGKARG_RENDER pRender
) {
    UNREFERENCED_PARAMETER(hContext);
    UNREFERENCED_PARAMETER(pRender);
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyPresent(
    IN_CONST_HANDLE hContext,
    INOUT_PDXGKARG_PRESENT pPresent
) {
    UNREFERENCED_PARAMETER(hContext);
    UNREFERENCED_PARAMETER(pPresent);
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyControlInterrupt(
    IN_CONST_HANDLE hAdapter,
    IN_CONST_DXGK_INTERRUPT_TYPE InterruptType,
    IN_BOOLEAN EnableInterrupt
) {
    UNREFERENCED_PARAMETER(hAdapter);
    UNREFERENCED_PARAMETER(InterruptType);
    UNREFERENCED_PARAMETER(EnableInterrupt);
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyCalibrateGpuClock(
    IN_CONST_HANDLE hAdapter,
    IN_UINT32 NodeOrdinal,
    IN_UINT32 EngineOrdinal,
    OUT_PDXGKARG_CALIBRATEGPUCLOCK pClockCalibration
) {
    UNREFERENCED_PARAMETER(hAdapter);
    UNREFERENCED_PARAMETER(NodeOrdinal);
    UNREFERENCED_PARAMETER(EngineOrdinal);
    if (pClockCalibration) {
        LARGE_INTEGER freq, qpc;
        qpc = KeQueryPerformanceCounter(&freq);
        pClockCalibration->GpuClockCounter = (ULONGLONG)qpc.QuadPart;
        pClockCalibration->CpuClockCounter = (ULONGLONG)qpc.QuadPart;
    }
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummySetStablePowerState(
    IN_CONST_HANDLE hAdapter,
    IN_CONST_PDXGKARG_SETSTABLEPOWERSTATE pArgs
) {
    UNREFERENCED_PARAMETER(hAdapter);
    UNREFERENCED_PARAMETER(pArgs);
    return STATUS_SUCCESS;
}

static SIZE_T APIENTRY DummyGetRootPageTableSize(
    IN_CONST_HANDLE hAdapter,
    INOUT_PDXGKARG_GETROOTPAGETABLESIZE pArgs
) {
    UNREFERENCED_PARAMETER(hAdapter);
    UNREFERENCED_PARAMETER(pArgs);
    return 4096;
}

static VOID APIENTRY DummySetRootPageTable(
    IN_CONST_HANDLE hAdapter,
    IN_CONST_PDXGKARG_SETROOTPAGETABLE pArgs
) {
    UNREFERENCED_PARAMETER(hAdapter);
    UNREFERENCED_PARAMETER(pArgs);
}

static NTSTATUS APIENTRY DummyCancelCommand(
    IN_CONST_HANDLE hAdapter,
    IN_CONST_PDXGKARG_CANCELCOMMAND pCancelCommand
) {
    UNREFERENCED_PARAMETER(hAdapter);
    UNREFERENCED_PARAMETER(pCancelCommand);
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyResetEngine(
    IN_CONST_HANDLE hAdapter,
    INOUT_PDXGKARG_RESETENGINE pResetEngine
) {
    UNREFERENCED_PARAMETER(hAdapter);
    if (pResetEngine) {
        pResetEngine->LastAbortedFenceId = 0;
    }
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyQueryDependentEngineGroup(
    IN_CONST_HANDLE hAdapter,
    INOUT_PDXGKARG_QUERYDEPENDENTENGINEGROUP pArgs
) {
    UNREFERENCED_PARAMETER(hAdapter);
    if (pArgs) {
        pArgs->DependentNodeOrdinalMask = (1ULL << pArgs->NodeOrdinal);
    }
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyQueryEngineStatus(
    IN_CONST_HANDLE hAdapter,
    INOUT_PDXGKARG_QUERYENGINESTATUS pArgs
) {
    UNREFERENCED_PARAMETER(hAdapter);
    if (pArgs) {
        pArgs->ResponsiveStatus.Responsive = 1;
    }
    return STATUS_SUCCESS;
}

static NTSTATUS APIENTRY DummyEscape(
    IN_CONST_HANDLE hAdapter,
    IN_CONST_PDXGKARG_ESCAPE pEscape
) {
    PDUMMY_KMD_CONTEXT ctx = (PDUMMY_KMD_CONTEXT)hAdapter;
    if (!ctx || !pEscape || !pEscape->pPrivateDriverData) {
        return STATUS_INVALID_PARAMETER;
    }

    LONG rc = dummygpu_adapter_handle_escape(
        ctx->RustState,
        (PUCHAR)pEscape->pPrivateDriverData,
        pEscape->PrivateDriverDataSize
    );
    return (rc == 0) ? STATUS_SUCCESS : STATUS_INVALID_PARAMETER;
}

/* ---- DriverEntry ---- */

NTSTATUS DriverEntry(
    _In_ PDRIVER_OBJECT DriverObject,
    _In_ PUNICODE_STRING RegistryPath
) {
    DRIVER_INITIALIZATION_DATA init;
    RtlZeroMemory(&init, sizeof(init));

    init.Version = DXGKDDI_INTERFACE_VERSION_WDDM2_4;

    init.DxgkDdiAddDevice = DummyAddDevice;
    init.DxgkDdiStartDevice = DummyStartDevice;
    init.DxgkDdiStopDevice = DummyStopDevice;
    init.DxgkDdiRemoveDevice = DummyRemoveDevice;
    init.DxgkDdiDispatchIoRequest = DummyDispatchIoRequest;
    init.DxgkDdiInterruptRoutine = DummyInterruptRoutine;
    init.DxgkDdiDpcRoutine = DummyDpcRoutine;
    init.DxgkDdiQueryChildRelations = DummyQueryChildRelations;
    init.DxgkDdiQueryChildStatus = DummyQueryChildStatus;
    init.DxgkDdiQueryDeviceDescriptor = DummyQueryDeviceDescriptor;
    init.DxgkDdiSetPowerState = DummySetPowerState;
    init.DxgkDdiNotifyAcpiEvent = DummyNotifyAcpiEvent;
    init.DxgkDdiResetDevice = DummyResetDevice;
    init.DxgkDdiUnload = DummyUnload;
    init.DxgkDdiQueryInterface = DummyQueryInterface;
    init.DxgkDdiControlEtwLogging = DummyControlEtwLogging;

    init.DxgkDdiQueryAdapterInfo = DummyQueryAdapterInfo;
    init.DxgkDdiCreateDevice = DummyCreateDevice;
    init.DxgkDdiCreateAllocation = DummyCreateAllocation;
    init.DxgkDdiDestroyAllocation = DummyDestroyAllocation;
    init.DxgkDdiDescribeAllocation = DummyDescribeAllocation;
    init.DxgkDdiGetStandardAllocationDriverData = DummyGetStandardAllocationDriverData;
    init.DxgkDdiAcquireSwizzlingRange = DummyAcquireSwizzlingRange;
    init.DxgkDdiReleaseSwizzlingRange = DummyReleaseSwizzlingRange;
    init.DxgkDdiPatch = DummyPatch;
    init.DxgkDdiSubmitCommand = DummySubmitCommand;
    init.DxgkDdiPreemptCommand = DummyPreemptCommand;
    init.DxgkDdiBuildPagingBuffer = DummyBuildPagingBuffer;
    init.DxgkDdiResetFromTimeout = DummyResetFromTimeout;
    init.DxgkDdiRestartFromTimeout = DummyRestartFromTimeout;
    init.DxgkDdiEscape = DummyEscape;
    init.DxgkDdiCollectDbgInfo = DummyCollectDbgInfo;
    init.DxgkDdiQueryCurrentFence = DummyQueryCurrentFence;
    init.DxgkDdiOpenAllocation = DummyOpenAllocation;
    init.DxgkDdiCloseAllocation = DummyCloseAllocation;
    init.DxgkDdiRender = DummyRender;
    init.DxgkDdiPresent = DummyPresent;
    init.DxgkDdiCreateContext = DummyCreateContext;
    init.DxgkDdiDestroyContext = DummyDestroyContext;
    init.DxgkDdiDestroyDevice = DummyDestroyDevice;
    init.DxgkDdiControlInterrupt = DummyControlInterrupt;

    /* WDDM 1.2+ / 1.3+ / 2.0+ Render-Only & Task Manager Engine/Perf Support */
    init.DxgkDdiCancelCommand = DummyCancelCommand;
    init.DxgkDdiResetEngine = DummyResetEngine;
    init.DxgkDdiQueryDependentEngineGroup = DummyQueryDependentEngineGroup;
    init.DxgkDdiQueryEngineStatus = DummyQueryEngineStatus;
    init.DxgkDdiGetNodeMetadata = DummyGetNodeMetadata;
    init.DxgkDdiCalibrateGpuClock = DummyCalibrateGpuClock;
    init.DxgkDdiSetStablePowerState = DummySetStablePowerState;
    init.DxgkDdiCreateProcess = DummyCreateProcess;
    init.DxgkDdiDestroyProcess = DummyDestroyProcess;
    init.DxgkDdiSubmitCommandVirtual = DummySubmitCommandVirtual;
    init.DxgkDdiGetRootPageTableSize = DummyGetRootPageTableSize;
    init.DxgkDdiSetRootPageTable = DummySetRootPageTable;

    return DxgkInitialize(DriverObject, RegistryPath, &init);
}
