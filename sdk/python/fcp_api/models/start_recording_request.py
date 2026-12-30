from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.recording_destination import RecordingDestination
from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="StartRecordingRequest")



@_attrs_define
class StartRecordingRequest:
    """ 
        Attributes:
            path (None | str | Unset): Where the recording is written, under the tenant's directory; the
                extension picks the format (`.wav` or `.opus`). Absent: a WAV file
                under the tenant and the day, named for the call.
            destinations (list[RecordingDestination] | None | Unset): Where the recording goes: a file on the node, the
                platform's SIPREC
                recording servers (`docs/SIPREC.md`), or both. Absent: the tenant's
                `recording_destinations` (a file unless the tenant says otherwise).
     """

    path: None | str | Unset = UNSET
    destinations: list[RecordingDestination] | None | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        path: None | str | Unset
        if isinstance(self.path, Unset):
            path = UNSET
        else:
            path = self.path

        destinations: list[str] | None | Unset
        if isinstance(self.destinations, Unset):
            destinations = UNSET
        elif isinstance(self.destinations, list):
            destinations = []
            for destinations_type_0_item_data in self.destinations:
                destinations_type_0_item = destinations_type_0_item_data.value
                destinations.append(destinations_type_0_item)


        else:
            destinations = self.destinations


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
        })
        if path is not UNSET:
            field_dict["path"] = path
        if destinations is not UNSET:
            field_dict["destinations"] = destinations

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        def _parse_path(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        path = _parse_path(d.pop("path", UNSET))


        def _parse_destinations(data: object) -> list[RecordingDestination] | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, list):
                    raise TypeError()
                destinations_type_0 = []
                _destinations_type_0 = data
                for destinations_type_0_item_data in (_destinations_type_0):
                    destinations_type_0_item = RecordingDestination(destinations_type_0_item_data)



                    destinations_type_0.append(destinations_type_0_item)

                return destinations_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(list[RecordingDestination] | None | Unset, data)

        destinations = _parse_destinations(d.pop("destinations", UNSET))


        start_recording_request = cls(
            path=path,
            destinations=destinations,
        )


        start_recording_request.additional_properties = d
        return start_recording_request

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
