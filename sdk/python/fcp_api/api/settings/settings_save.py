from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.error_response import ErrorResponse
from ...models.settings_change_input import SettingsChangeInput
from ...models.settings_saved_view import SettingsSavedView
from typing import cast



def _get_kwargs(
    *,
    body: SettingsChangeInput,

) -> dict[str, Any]:
    headers: dict[str, Any] = {}


    

    

    _kwargs: dict[str, Any] = {
        "method": "put",
        "url": "/api/v1/system/settings",
    }

    _kwargs["json"] = body.to_dict()

    headers["Content-Type"] = "application/json"

    _kwargs["headers"] = headers
    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ErrorResponse | SettingsSavedView:
    if response.status_code == 200:
        response_200 = SettingsSavedView.from_dict(response.json())



        return response_200

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ErrorResponse | SettingsSavedView]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: AuthenticatedClient | Client,
    body: SettingsChangeInput,

) -> Response[ErrorResponse | SettingsSavedView]:
    """ PUT /system/settings — save a change set: every key checked against
    its schema and the layers its scope allows, the services it touches
    resolved and put through their own checks, all saved as one change.

    Args:
        body (SettingsChangeInput): A change set: validated as a whole, saved as one change.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | SettingsSavedView]
     """


    kwargs = _get_kwargs(
        body=body,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    *,
    client: AuthenticatedClient | Client,
    body: SettingsChangeInput,

) -> ErrorResponse | SettingsSavedView | None:
    """ PUT /system/settings — save a change set: every key checked against
    its schema and the layers its scope allows, the services it touches
    resolved and put through their own checks, all saved as one change.

    Args:
        body (SettingsChangeInput): A change set: validated as a whole, saved as one change.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | SettingsSavedView
     """


    return sync_detailed(
        client=client,
body=body,

    ).parsed

async def asyncio_detailed(
    *,
    client: AuthenticatedClient | Client,
    body: SettingsChangeInput,

) -> Response[ErrorResponse | SettingsSavedView]:
    """ PUT /system/settings — save a change set: every key checked against
    its schema and the layers its scope allows, the services it touches
    resolved and put through their own checks, all saved as one change.

    Args:
        body (SettingsChangeInput): A change set: validated as a whole, saved as one change.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | SettingsSavedView]
     """


    kwargs = _get_kwargs(
        body=body,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    *,
    client: AuthenticatedClient | Client,
    body: SettingsChangeInput,

) -> ErrorResponse | SettingsSavedView | None:
    """ PUT /system/settings — save a change set: every key checked against
    its schema and the layers its scope allows, the services it touches
    resolved and put through their own checks, all saved as one change.

    Args:
        body (SettingsChangeInput): A change set: validated as a whole, saved as one change.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | SettingsSavedView
     """


    return (await asyncio_detailed(
        client=client,
body=body,

    )).parsed
