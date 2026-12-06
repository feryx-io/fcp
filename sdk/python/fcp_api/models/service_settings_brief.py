from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="ServiceSettingsBrief")



@_attrs_define
class ServiceSettingsBrief:
    """ A node's settings, in brief.

        Attributes:
            version (int): The store's version it applied.
            source (str): `admin`, `last_known_good` or `bootstrap_only`.
            behind (bool): Its version is older than the store's.
            pending_restart (list[str]): Restart-only keys waiting for its next start.
            drift (int): How many keys its file still sets that the store holds.
            pins (int): How many keys its environment or command line pins.
            error (None | str | Unset): The last thing that went wrong fetching or applying.
     """

    version: int
    source: str
    behind: bool
    pending_restart: list[str]
    drift: int
    pins: int
    error: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        version = self.version

        source = self.source

        behind = self.behind

        pending_restart = self.pending_restart



        drift = self.drift

        pins = self.pins

        error: None | str | Unset
        if isinstance(self.error, Unset):
            error = UNSET
        else:
            error = self.error


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "version": version,
            "source": source,
            "behind": behind,
            "pending_restart": pending_restart,
            "drift": drift,
            "pins": pins,
        })
        if error is not UNSET:
            field_dict["error"] = error

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        version = d.pop("version")

        source = d.pop("source")

        behind = d.pop("behind")

        pending_restart = cast(list[str], d.pop("pending_restart"))


        drift = d.pop("drift")

        pins = d.pop("pins")

        def _parse_error(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        error = _parse_error(d.pop("error", UNSET))


        service_settings_brief = cls(
            version=version,
            source=source,
            behind=behind,
            pending_restart=pending_restart,
            drift=drift,
            pins=pins,
            error=error,
        )


        service_settings_brief.additional_properties = d
        return service_settings_brief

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
