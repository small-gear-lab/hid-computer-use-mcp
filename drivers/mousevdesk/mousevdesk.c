// mousevdesk: an upper filter for the absolute mouse of the USB HID device.
//
// Windows maps the 0..65535 range of an absolute mouse onto the primary monitor unless the mouse
// input record carries MOUSE_VIRTUAL_DESKTOP, in which case the range spans the whole virtual
// desktop (every monitor). A HID device cannot ask for that, so this filter sets the flag on the
// absolute moves of the devices it is installed on, and on nothing else.
//
// The structure follows Microsoft's moufiltr sample (MIT licence): the filter sits above mouhid on
// one HID device node, hooks the connection to mouclass (IOCTL_INTERNAL_MOUSE_CONNECT) and calls the
// original service callback with the records it has changed.

#include <ntddk.h>
#include <wdf.h>
#include <kbdmou.h>
#include <ntddmou.h>

typedef struct _DEVICE_CONTEXT {
    CONNECT_DATA UpperConnectData;
} DEVICE_CONTEXT, *PDEVICE_CONTEXT;

WDF_DECLARE_CONTEXT_TYPE_WITH_NAME(DEVICE_CONTEXT, DeviceGetContext)

DRIVER_INITIALIZE DriverEntry;
EVT_WDF_DRIVER_DEVICE_ADD MouseVdeskDeviceAdd;
EVT_WDF_IO_QUEUE_IO_INTERNAL_DEVICE_CONTROL MouseVdeskInternalIoctl;

static VOID MouseVdeskServiceCallback(
    PDEVICE_OBJECT DeviceObject,
    PMOUSE_INPUT_DATA InputDataStart,
    PMOUSE_INPUT_DATA InputDataEnd,
    PULONG InputDataConsumed)
{
    WDFDEVICE device = WdfWdmDeviceGetWdfDeviceHandle(DeviceObject);
    PDEVICE_CONTEXT context = DeviceGetContext(device);
    PMOUSE_INPUT_DATA record;

    for (record = InputDataStart; record < InputDataEnd; record++) {
        if (record->Flags & MOUSE_MOVE_ABSOLUTE) {
            record->Flags |= MOUSE_VIRTUAL_DESKTOP;
        }
    }

    (*(PSERVICE_CALLBACK_ROUTINE)(ULONG_PTR)context->UpperConnectData.ClassService)(
        context->UpperConnectData.ClassDeviceObject,
        InputDataStart,
        InputDataEnd,
        InputDataConsumed);
}

NTSTATUS DriverEntry(PDRIVER_OBJECT DriverObject, PUNICODE_STRING RegistryPath)
{
    WDF_DRIVER_CONFIG config;

    WDF_DRIVER_CONFIG_INIT(&config, MouseVdeskDeviceAdd);
    return WdfDriverCreate(DriverObject, RegistryPath, WDF_NO_OBJECT_ATTRIBUTES, &config, WDF_NO_HANDLE);
}

NTSTATUS MouseVdeskDeviceAdd(WDFDRIVER Driver, PWDFDEVICE_INIT DeviceInit)
{
    WDF_OBJECT_ATTRIBUTES attributes;
    WDF_IO_QUEUE_CONFIG queueConfig;
    WDFDEVICE device;
    NTSTATUS status;

    UNREFERENCED_PARAMETER(Driver);

    WdfFdoInitSetFilter(DeviceInit);

    WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&attributes, DEVICE_CONTEXT);
    status = WdfDeviceCreate(&DeviceInit, &attributes, &device);
    if (!NT_SUCCESS(status)) {
        return status;
    }

    // Everything but the internal ioctls goes down untouched (the default queue is not created for
    // a filter unless asked; requests we do not handle are forwarded by the framework).
    WDF_IO_QUEUE_CONFIG_INIT_DEFAULT_QUEUE(&queueConfig, WdfIoQueueDispatchParallel);
    queueConfig.EvtIoInternalDeviceControl = MouseVdeskInternalIoctl;
    return WdfIoQueueCreate(device, &queueConfig, WDF_NO_OBJECT_ATTRIBUTES, WDF_NO_HANDLE);
}

VOID MouseVdeskInternalIoctl(
    WDFQUEUE Queue,
    WDFREQUEST Request,
    size_t OutputBufferLength,
    size_t InputBufferLength,
    ULONG IoControlCode)
{
    WDFDEVICE device = WdfIoQueueGetDevice(Queue);
    PDEVICE_CONTEXT context = DeviceGetContext(device);
    PCONNECT_DATA connect = NULL;
    NTSTATUS status = STATUS_SUCCESS;
    WDF_REQUEST_SEND_OPTIONS options;

    UNREFERENCED_PARAMETER(OutputBufferLength);

    if (IoControlCode == IOCTL_INTERNAL_MOUSE_CONNECT) {
        if (context->UpperConnectData.ClassService != NULL) {
            status = STATUS_SHARING_VIOLATION;
        } else if (InputBufferLength < sizeof(CONNECT_DATA)) {
            status = STATUS_INVALID_PARAMETER;
        } else {
            status = WdfRequestRetrieveInputBuffer(Request, sizeof(CONNECT_DATA), (PVOID*)&connect, NULL);
        }
        if (!NT_SUCCESS(status)) {
            WdfRequestComplete(Request, status);
            return;
        }

        // Remember who is above us, and put ourselves in between.
        context->UpperConnectData = *connect;
        connect->ClassDeviceObject = WdfDeviceWdmGetDeviceObject(device);
        connect->ClassService = (PVOID)(ULONG_PTR)MouseVdeskServiceCallback;
    }

    WdfRequestFormatRequestUsingCurrentType(Request);
    WDF_REQUEST_SEND_OPTIONS_INIT(&options, WDF_REQUEST_SEND_OPTION_SEND_AND_FORGET);
    if (!WdfRequestSend(Request, WdfDeviceGetIoTarget(device), &options)) {
        WdfRequestComplete(Request, WdfRequestGetStatus(Request));
    }
}
